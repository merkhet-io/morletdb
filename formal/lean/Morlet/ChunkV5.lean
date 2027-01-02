import Morlet.ChunkV6

/-! # Version-5 chunks: Grizzbit 2.1 (issue #751, step 4)

`crates/grizzbit/src/g21.rs`: `decode_body`, `parse_flags`, `take`, `read_exceptions`, `positions_from_gaps`,
`first_occurrence_slots`, and the layouts `encode_plan`, `corrections` and `put_exceptions` write
(`docs/chunk-format.md`, "Version 5"). The checksum and `verified` are those of `Morlet.Chunk`, the grid and its
value function `gv` too; every stream may use the LPC predictor (`Morlet.Lpc`).

Version 5 is the grid kind of versions 2 and 3 with a flags byte (offset present, correction mode), an index stream
that may be LPC, and four correction modes: none, per sample, a table per distinct index with exceptions, and
exceptions only. An exception block is a count, then the gaps between positions and the corrections at them, each a
length-prefixed stream.

The encoder's search (grid fit, LPC, the majority table, the choice between the modes) is not modelled. The table
and exception positions are inputs: any table and any strictly increasing positions that, with the corrections at
those positions, reproduce every sample (`Enc5.Ok`); Rust's choices are one instance. `first_occurrence_slots` is
modelled by its definition (slot = rank of the index's first occurrence); Rust's two implementations of it (a
direct map and a sort) are tested against each other, not proved here. -/
namespace Morlet.ChunkV5
open Morlet.Bitstream Morlet.BitWriter Morlet.Codec Morlet.Chunk Morlet.Lpc Morlet.ChunkV6

/-! ## Slots, positions and exceptions -/

/-- The distinct indices in order of first occurrence. -/
def distinct (ks : List Word) : List Word :=
  ks.foldl (fun acc k => if k ∈ acc then acc else acc ++ [k]) []

/-- `first_occurrence_slots`: each index's rank among the distinct indices, by first occurrence. -/
def slots (ks : List Word) : List Nat :=
  let d := distinct ks
  ks.map fun k => d.idxOf k

/-- `positions_from_gaps` from `next`: every gap non-negative (as an `i64`) and every position below `n`. -/
def posFromGaps (n : Nat) : Nat → List Word → Option (List Nat)
  | _, [] => some []
  | next, g :: gs =>
    if g.msb then none else
    if n ≤ next + g.toNat then none else
    (posFromGaps n (next + g.toNat + 1) gs).map ((next + g.toNat) :: ·)

/-- The gaps `put_exceptions` writes: the first position, then each distance to the previous position minus one. -/
def gapsOf : Nat → List Nat → List Nat
  | _, [] => []
  | next, p :: ps => (p - next) :: gapsOf (p + 1) ps

/-- Positions strictly increasing from `next` and below `n`. -/
def IncFrom (n : Nat) : Nat → List Nat → Prop
  | _, [] => True
  | next, p :: ps => next ≤ p ∧ p < n ∧ IncFrom n (p + 1) ps

/-- `take`: a varint length, then that many bytes. -/
def takeBytes (bs : List Nat) : Option (List Nat × List Nat) :=
  match getVarint bs with
  | none => none
  | some (len, rest) => if rest.length < len then none else some (rest.take len, rest.drop len)

/-- `read_exceptions`: the count `m ≤ n`; for `m > 0` the gap stream and the value stream, `m` values each; then
the positions from the gaps. Returns positions, corrections and the bytes after the block. -/
def readExc (n : Nat) (bs : List Nat) : Option (List Nat × List Word × List Nat) :=
  match getVarint bs with
  | none => none
  | some (m, rest) =>
    if n < m then none else
    if m = 0 then some ([], [], rest) else
    match takeBytes rest with
    | none => none
    | some (gb, rest) =>
      match decIntsL true m gb with
      | none => none
      | some gaps =>
        match takeBytes rest with
        | none => none
        | some (vb, rest) =>
          match decIntsL true m vb with
          | none => none
          | some vals =>
            match posFromGaps n 0 gaps with
            | none => none
            | some ps => some (ps, vals, rest)

/-- A corrected grid value: `float_from_ordered(ordered_bits(grid.value(k)).wrapping_add(c))`. -/
def fixed (gv : Grid → Word → Word) (g : Grid) (k c : Word) : Word :=
  floatBitsFromOrdered (orderedBits (gv g k) + c)

/-- The exceptions replace the value at their positions: `values[i] = fixed(ints[i], c)`. -/
def applyExc (gv : Grid → Word → Word) (g : Grid) (ks vals : List Word) (pcs : List (Nat × Word)) : List Word :=
  pcs.foldl (fun acc q => acc.set q.1 (fixed gv g (ks.getD q.1 0) q.2)) vals

/-! ## The decoder -/

/-- The bytes after the index stream, by correction mode. -/
def decFix (gv : Grid → Word → Word) (g : Grid) (n : Nat) (ks : List Word) (fixMode : Nat) (rest : List Nat) :
    Option (List Word) :=
  if fixMode = 0 then (if rest = [] then some (ks.map (gv g)) else none)
  else if fixMode = 1 then (decIntsL true n rest).map fun cs => List.zipWith (fixed gv g) ks cs
  else if fixMode = 2 then
    match readExc n rest with
    | none => none
    | some (ps, cs, rest) =>
      match decIntsL true (distinct ks).length rest with
      | none => none
      | some tbl =>
        some (applyExc gv g ks (List.zipWith (fun k s => fixed gv g k (tbl.getD s 0)) ks (slots ks)) (ps.zip cs))
  else
    match readExc n rest with
    | none => none
    | some (ps, cs, rest) =>
      if ps = [] then none else
      if rest ≠ [] then none else
      some (applyExc gv g ks (ks.map (gv g)) (ps.zip cs))

/-- After the header: the index stream with its length, then the corrections. -/
def decTail5 (gv : Grid → Word → Word) (g : Grid) (n fixMode : Nat) (t : List Nat) : Option (List Word) :=
  match takeBytes t with
  | none => none
  | some (idx, rest) =>
    match decIntsL true n idx with
    | none => none
    | some ks => decFix gv g n ks fixMode rest

/-- The mode byte, the scale and (with the offset flag) the offset, checked as Rust checks them ("grid header"). -/
def decGrid5 (gv : Grid → Word → Word) (shifted : Bool) (n fixMode : Nat) : List Nat → Option (List Word)
  | [] => none
  | mode :: rest =>
    if rest.length < (if shifted then 16 else 8) then none else
    let g : Grid := ⟨mode, leWord (rest.take 8), if shifted then some (leWord ((rest.drop 8).take 8)) else none⟩
    if ¬ (mode ≤ 1 ∧ scaleOk g.scale = true ∧ g.offset.all finite = true) then none else
    decTail5 gv g n fixMode (rest.drop (if shifted then 16 else 8))

/-- `decode_body` of `g21` after `verified`: version 5 and kind 1, `n` in 1..=32768, the flags (bits 3–7 zero:
bit 0 the offset, bits 1–2 the correction mode), then the grid. -/
def decBody5 (gv : Grid → Word → Word) : List Nat → Option (List Word)
  | v :: kind :: rest =>
    if v ≠ 5 ∨ kind ≠ 1 then none else
    match getVarint rest with
    | none => none
    | some (n, rest) =>
      if n = 0 ∨ 32768 < n then none else
      match rest with
      | [] => none
      | flags :: rest => if 8 ≤ flags then none else decGrid5 gv (flags % 2 = 1) n (flags / 2) rest
  | _ => none

/-- `decode` for version 5: the checksum, the body, then `validate` on every sample. -/
def decode5 (crc : List Nat → Nat) (gv : Grid → Word → Word) (e : List Nat) : Option (List Word) :=
  match verified crc e with
  | none => none
  | some body =>
    match decBody5 gv body with
    | none => none
    | some xs => if xs.all valid then some xs else none

/-! ## The encoder -/

/-- The correction section the encoder chose: none, per sample, a table with exceptions, or exceptions only. The
exceptions are positions with the streams of their gaps and of their corrections. -/
inductive Fix5
  | none
  | samples (fs : AnyStream)
  | table (ps : List Nat) (gs vs : AnyStream) (tbl : List Word) (ts : AnyStream)
  | exceptions (ps : List Nat) (gs vs : AnyStream)

def Fix5.mode : Fix5 → Nat
  | .none => 0
  | .samples _ => 1
  | .table .. => 2
  | .exceptions .. => 3

/-- The corrections at the exception positions: `fix[p]` for each position `p`. -/
def excVals (cs : List Word) (ps : List Nat) : List Word := ps.map fun p => cs.getD p 0

/-- `put_exceptions`. -/
def excBytes (cs : List Word) (ps : List Nat) (gs vs : AnyStream) : List Nat :=
  let gb := gs.enc ((gapsOf 0 ps).map (BitVec.ofNat 64))
  let vb := vs.enc (excVals cs ps)
  putVarint ps.length ++ (if ps = [] then [] else putVarint gb.length ++ (gb ++ (putVarint vb.length ++ vb)))

def fixBytes5 (cs : List Word) : Fix5 → List Nat
  | .none => []
  | .samples fs => fs.enc cs
  | .table ps gs vs tbl ts => excBytes cs ps gs vs ++ ts.enc tbl
  | .exceptions ps gs vs => excBytes cs ps gs vs

/-- A version-5 coding: the grid (offset present or not, mode, scale, offset), the indices and their stream, and the
correction section. -/
structure Enc5 where
  shifted : Bool
  mode : Nat
  scale : Word
  offset : Word
  ks : List Word
  sk : AnyStream
  fix : Fix5

def Enc5.grid (e : Enc5) : Grid := Enc.gridOf e.shifted e.mode e.scale e.offset

/-- `encode_plan`: the header, the index stream with its length, the correction section. -/
def encBody5 (gv : Grid → Word → Word) (xs : List Word) (e : Enc5) : List Nat :=
  let idx := e.sk.enc e.ks
  [5, 1] ++ putVarint xs.length ++ [(if e.shifted then 1 else 0) + 2 * e.fix.mode, e.mode] ++ le64 e.scale ++
    (if e.shifted then le64 e.offset else []) ++ putVarint idx.length ++ idx ++
    fixBytes5 (corrections gv e.grid xs e.ks) e.fix

def encode5 (crc : List Nat → Nat) (gv : Grid → Word → Word) (xs : List Word) (e : Enc5) : List Nat :=
  encBody5 gv xs e ++ le32 (crc (encBody5 gv xs e))

/-- Exceptions the writer can write and the decoder reads back: strictly increasing positions below `n`, streams for
their gaps and their corrections, each shorter than 2^64 bytes. -/
def ExcOk (cs : List Word) (n : Nat) (ps : List Nat) (gs vs : AnyStream) : Prop :=
  IncFrom n 0 ps ∧ (ps ≠ [] →
    gs.Ok ((gapsOf 0 ps).map (BitVec.ofNat 64)) ∧ (gs.enc ((gapsOf 0 ps).map (BitVec.ofNat 64))).length < 2 ^ 64 ∧
    vs.Ok (excVals cs ps) ∧ (vs.enc (excVals cs ps)).length < 2 ^ 64)

def Fix5.Ok (gv : Grid → Word → Word) (g : Grid) (xs ks : List Word) : Fix5 → Prop
  | .none => ks.map (gv g) = xs
  | .samples fs => fs.Ok (corrections gv g xs ks)
  | .table ps gs vs tbl ts =>
    ExcOk (corrections gv g xs ks) xs.length ps gs vs ∧ tbl.length = (distinct ks).length ∧ ts.Ok tbl ∧
      ∀ i < xs.length, i ∉ ps → fixed gv g (ks.getD i 0) (tbl.getD ((slots ks).getD i 0) 0) = xs.getD i 0
  | .exceptions ps gs vs =>
    ps ≠ [] ∧ ExcOk (corrections gv g xs ks) xs.length ps gs vs ∧
      ∀ i < xs.length, i ∉ ps → gv g (ks.getD i 0) = xs.getD i 0

def Enc5.Ok (gv : Grid → Word → Word) (xs : List Word) (e : Enc5) : Prop :=
  e.mode ≤ 1 ∧ scaleOk e.scale = true ∧ (e.shifted = true → finite e.offset = true) ∧ e.ks.length = xs.length ∧
    e.sk.Ok e.ks ∧ (e.sk.enc e.ks).length < 2 ^ 64 ∧ e.fix.Ok gv e.grid xs e.ks

/-! ## Lemmas -/

theorem incFrom_lt (n : Nat) : ∀ (ps : List Nat) next, IncFrom n next ps → ∀ p ∈ ps, next ≤ p ∧ p < n := by
  intro ps
  induction ps with
  | nil => intro _ _ p hp; simp at hp
  | cons q qs ih =>
    intro next h p hp
    obtain ⟨h1, h2, h3⟩ := h
    rcases List.mem_cons.mp hp with rfl | hp
    · exact ⟨h1, h2⟩
    · have := ih (q + 1) h3 p hp; omega

theorem incFrom_length (n : Nat) : ∀ (ps : List Nat) next, IncFrom n next ps → next + ps.length ≤ n ∨ ps = [] := by
  intro ps
  induction ps with
  | nil => intro _ _; right; rfl
  | cons q qs ih =>
    intro next h
    obtain ⟨h1, h2, h3⟩ := h
    left
    rcases ih (q + 1) h3 with h | h
    · simp only [List.length_cons]; omega
    · subst h; simp only [List.length_cons, List.length_nil]; omega

theorem gapsOf_length : ∀ (ps : List Nat) next, (gapsOf next ps).length = ps.length := by
  intro ps
  induction ps with
  | nil => intro _; rfl
  | cons q qs ih => intro next; simp [gapsOf, ih]

/-- **Gaps read back to the positions** they were written from, for strictly increasing positions below `n`. -/
theorem posFromGaps_gapsOf (n : Nat) (hn : n ≤ 32768) :
    ∀ (ps : List Nat) next, IncFrom n next ps → posFromGaps n next ((gapsOf next ps).map (BitVec.ofNat 64)) = some ps := by
  intro ps
  induction ps with
  | nil => intro _ _; rfl
  | cons q qs ih =>
    intro next h
    obtain ⟨h1, h2, h3⟩ := h
    have ht : (BitVec.ofNat 64 (q - next)).toNat = q - next := by simp; omega
    have hm : (BitVec.ofNat 64 (q - next)).msb = false := by
      rw [BitVec.msb_eq_decide, ht]; simp; omega
    simp only [gapsOf, List.map_cons, posFromGaps, hm, ht, Bool.false_eq_true, if_false,
      show next + (q - next) = q by omega, if_neg (show ¬ n ≤ q by omega), ih (q + 1) h3, Option.map_some]

theorem takeBytes_enc (bs t : List Nat) (h : bs.length < 2 ^ 64) :
    takeBytes (putVarint bs.length ++ (bs ++ t)) = some (bs, t) := by
  simp [takeBytes, getVarint_putVarint _ _ h, List.take_left', List.drop_left']

/-- **An exception block decodes to the positions and corrections written**, leaving the bytes after it. -/
theorem readExc_enc (cs : List Word) (n : Nat) (ps : List Nat) (gs vs : AnyStream) (t : List Nat) (hn : n ≤ 32768)
    (h : ExcOk cs n ps gs vs) : readExc n (excBytes cs ps gs vs ++ t) = some (ps, excVals cs ps, t) := by
  obtain ⟨hinc, hst⟩ := h
  have hlen : ps.length ≤ n := by rcases incFrom_length n ps 0 hinc with h | h <;> simp_all
  unfold readExc excBytes
  by_cases hp : ps = []
  · subst hp
    simp [getVarint_putVarint _ _ (show (0 : Nat) < 2 ^ 64 by decide), excVals]
  · obtain ⟨hg, hgl, hv, hvl⟩ := hst hp
    have hpl : ps.length ≠ 0 := by simpa using hp
    have hgi := any_roundtrip gs _ hg
    have hvi := any_roundtrip vs _ hv
    rw [List.length_map, gapsOf_length] at hgi
    rw [show (excVals cs ps).length = ps.length by simp [excVals]] at hvi
    simp only [if_neg hp, List.append_assoc, getVarint_putVarint _ _ (show ps.length < 2 ^ 64 by omega),
      if_neg (show ¬ n < ps.length by omega), if_neg hpl, takeBytes_enc _ _ hgl, hgi, takeBytes_enc _ _ hvl, hvi,
      posFromGaps_gapsOf n hn ps 0 hinc]

theorem zip_map_self (ps : List Nat) (h : Nat → Word) : ps.zip (ps.map h) = ps.map fun p => (p, h p) := by
  induction ps with
  | nil => rfl
  | cons p ps ih => simp [ih]

/-- Setting every listed position to the sample there restores the samples, when the other positions already hold
them. Order and repetition do not matter. -/
theorem foldl_set (xs : List Word) (F : Nat × Word → Word) :
    ∀ (pcs : List (Nat × Word)) (vals : List Word), vals.length = xs.length →
      (∀ q ∈ pcs, q.1 < xs.length ∧ F q = xs.getD q.1 0) →
      (∀ j < xs.length, j ∉ pcs.map Prod.fst → vals.getD j 0 = xs.getD j 0) →
      pcs.foldl (fun acc q => acc.set q.1 (F q)) vals = xs := by
  intro pcs
  induction pcs with
  | nil =>
    intro vals hl _ hj
    apply List.ext_getElem hl
    intro j h1 h2
    have := hj j h2 (by simp)
    simp only [List.getD_eq_getElem?_getD, List.getElem?_eq_getElem h1, List.getElem?_eq_getElem h2,
      Option.getD_some] at this
    exact this
  | cons q pcs ih =>
    intro vals hl hq hj
    simp only [List.foldl_cons]
    obtain ⟨hq1, hq2⟩ := hq q List.mem_cons_self
    apply ih _ (by simp [hl]) (fun r hr => hq r (List.mem_cons_of_mem _ hr))
    intro j hj1 hj2
    by_cases hjq : q.1 = j
    · subst hjq
      simp only [List.getD_eq_getElem?_getD, List.getElem?_set, if_true, show q.1 < vals.length by omega,
        Option.getD_some]
      rw [hq2, List.getD_eq_getElem?_getD]
    · simp only [List.getD_eq_getElem?_getD, List.getElem?_set, if_neg hjq]
      have := hj j hj1 (by simp only [List.map_cons, List.mem_cons, not_or]; exact ⟨fun h => hjq h.symm, hj2⟩)
      simpa only [List.getD_eq_getElem?_getD] using this

theorem fixed_corrections (gv : Grid → Word → Word) (g : Grid) (xs ks : List Word) (hk : ks.length = xs.length)
    (i : Nat) (hi : i < xs.length) : fixed gv g (ks.getD i 0) ((corrections gv g xs ks).getD i 0) = xs.getD i 0 := by
  have hc : (corrections gv g xs ks).getD i 0 = orderedBits (xs.getD i 0) - orderedBits (gv g (ks.getD i 0)) := by
    simp only [corrections, List.getD_eq_getElem?_getD, List.getElem?_zipWith,
      List.getElem?_eq_getElem hi, List.getElem?_eq_getElem (show i < ks.length by omega), Option.getD_some]
  rw [hc]
  exact correction_restores_bits _ _

/-- The exceptions restore the samples: applying the corrections at the exception positions to values that already
match everywhere else gives the samples. -/
theorem applyExc_restore (gv : Grid → Word → Word) (g : Grid) (xs ks vals : List Word) (ps : List Nat)
    (hk : ks.length = xs.length) (hv : vals.length = xs.length) (hps : ∀ p ∈ ps, p < xs.length)
    (hout : ∀ j < xs.length, j ∉ ps → vals.getD j 0 = xs.getD j 0) :
    applyExc gv g ks vals (ps.zip (excVals (corrections gv g xs ks) ps)) = xs := by
  unfold applyExc excVals
  rw [zip_map_self]
  apply foldl_set xs _ _ vals hv
  · intro q hq
    simp only [List.mem_map] at hq
    obtain ⟨p, hp, rfl⟩ := hq
    exact ⟨hps p hp, fixed_corrections gv g xs ks hk p (hps p hp)⟩
  · intro j hj hn
    exact hout j hj (by simpa [List.map_map, Function.comp_def] using hn)

theorem decFix_enc (gv : Grid → Word → Word) (g : Grid) (xs ks : List Word) (f : Fix5) (hk : ks.length = xs.length)
    (hn : xs.length ≤ 32768) (h : f.Ok gv g xs ks) :
    decFix gv g xs.length ks f.mode (fixBytes5 (corrections gv g xs ks) f) = some xs := by
  have hcl : (corrections gv g xs ks).length = xs.length := corrections_length gv g xs ks hk
  cases f with
  | none => simp only [Fix5.Ok] at h; simp [decFix, Fix5.mode, fixBytes5, h]
  | samples fs =>
    have hc := any_roundtrip fs _ h
    rw [hcl] at hc
    simp only [decFix, Fix5.mode, fixBytes5, if_neg (show (1 : Nat) ≠ 0 by decide), if_true, hc, Option.map_some]
    exact congrArg some (corrections_restore gv g xs ks hk.symm)
  | table ps gs vs tbl ts =>
    obtain ⟨hex, htl, hts, hout⟩ := h
    have ht := any_roundtrip ts _ hts
    rw [htl] at ht
    have hps : ∀ p ∈ ps, p < xs.length := fun p hp => (incFrom_lt _ ps 0 hex.1 p hp).2
    simp only [decFix, Fix5.mode, fixBytes5, if_neg (show (2 : Nat) ≠ 0 by decide),
      if_neg (show (2 : Nat) ≠ 1 by decide), if_true, readExc_enc _ _ _ _ _ _ hn hex, ht]
    refine congrArg some (applyExc_restore gv g xs ks _ ps hk (by simp [slots, hk]) hps ?_)
    intro j hj hjn
    rw [← hout j hj hjn]
    have hj' : j < ks.length := by omega
    have hjs : j < (slots ks).length := by simp [slots]; omega
    simp only [List.getD_eq_getElem?_getD, List.getElem?_zipWith, List.getElem?_eq_getElem hj',
      List.getElem?_eq_getElem hjs, Option.getD_some]
  | exceptions ps gs vs =>
    obtain ⟨hne, hex, hout⟩ := h
    have hps : ∀ p ∈ ps, p < xs.length := fun p hp => (incFrom_lt _ ps 0 hex.1 p hp).2
    have := readExc_enc _ _ _ _ _ [] hn hex
    rw [List.append_nil] at this
    simp only [decFix, Fix5.mode, fixBytes5, if_neg (show (3 : Nat) ≠ 0 by decide),
      if_neg (show (3 : Nat) ≠ 1 by decide), if_neg (show (3 : Nat) ≠ 2 by decide), this, if_neg hne,
      ne_eq, not_true_eq_false, if_false]
    refine congrArg some (applyExc_restore gv g xs ks _ ps hk (by simp [hk]) hps ?_)
    intro j hj hjn
    rw [← hout j hj hjn]
    have hj' : j < ks.length := by omega
    simp only [List.getD_eq_getElem?_getD, List.getElem?_map, List.getElem?_eq_getElem hj', Option.map_some,
      Option.getD_some]

theorem fix_mode_le (f : Fix5) : f.mode ≤ 3 := by cases f <;> simp [Fix5.mode]

theorem decGrid5_header (gv : Grid → Word → Word) (shifted : Bool) (n fm mode : Nat) (scale offset : Word)
    (t : List Nat) (hm : mode ≤ 1) (hs : scaleOk scale = true) (ho : shifted = true → finite offset = true) :
    decGrid5 gv shifted n fm (mode :: (le64 scale ++ ((if shifted then le64 offset else []) ++ t))) =
      decTail5 gv (Enc.gridOf shifted mode scale offset) n fm t := by
  have hl8 : (le64 scale).length = 8 := leBytes_length _ _
  have hlo : (le64 offset).length = 8 := leBytes_length _ _
  cases shifted with
  | false =>
    simp [decGrid5, Enc.gridOf, hl8, List.take_left', List.drop_left', leWord_le64, hm, hs]
    intro h; omega
  | true =>
    have h16 : (le64 scale ++ le64 offset).length = 16 := by simp [hl8, hlo]
    simp only [decGrid5, if_true, List.length_append, hl8, hlo, Enc.gridOf]
    rw [List.take_left' hl8, List.drop_left' hl8, List.take_left' hlo, ← List.append_assoc,
      List.drop_left' h16, leWord_le64, leWord_le64]
    simp [hm, hs, ho rfl]
    intro h; omega

theorem decBody5_encBody5 (gv : Grid → Word → Word) (xs : List Word) (e : Enc5)
    (hn : 0 < xs.length ∧ xs.length ≤ 32768) (he : e.Ok gv xs) : decBody5 gv (encBody5 gv xs e) = some xs := by
  obtain ⟨hm, hs, ho, hk, hsk, hlen, hfix⟩ := he
  have hi := any_roundtrip e.sk e.ks hsk
  rw [hk] at hi
  have hd := decFix_enc gv e.grid xs e.ks e.fix hk hn.2 hfix
  have hx : ¬ (xs.length = 0 ∨ 32768 < xs.length) := by omega
  have hfm := fix_mode_le e.fix
  have h8 : ¬ 8 ≤ (if e.shifted then 1 else 0) + 2 * e.fix.mode := by split <;> omega
  have hsh : decide (((if e.shifted then 1 else 0) + 2 * e.fix.mode) % 2 = 1) = e.shifted := by
    cases e.shifted <;> simp <;> omega
  have hdiv : ((if e.shifted then 1 else 0) + 2 * e.fix.mode) / 2 = e.fix.mode := by split <;> omega
  unfold encBody5
  simp only [List.cons_append, List.nil_append, List.append_assoc, decBody5,
    show ¬ ((5 : Nat) ≠ 5 ∨ (1 : Nat) ≠ 1) by simp, if_false,
    getVarint_putVarint _ _ (show xs.length < 2 ^ 64 by omega), if_neg hx, if_neg h8, hsh, hdiv]
  rw [decGrid5_header gv e.shifted xs.length e.fix.mode e.mode e.scale e.offset _ hm hs ho]
  unfold decTail5
  rw [takeBytes_enc _ _ hlen]
  simp only [hi]
  exact hd

theorem encBody5_head (gv : Grid → Word → Word) (xs : List Word) (e : Enc5) :
    ∃ rest, encBody5 gv xs e = 5 :: rest ∧ 2 ≤ rest.length := by
  have hp := putVarint_ne_nil xs.length
  have hp' : 1 ≤ (putVarint xs.length).length := by
    cases h : putVarint xs.length with
    | nil => exact absurd h hp
    | cons _ _ => simp
  simp only [encBody5, List.cons_append, List.nil_append]
  exact ⟨_, rfl, by simp only [List.length_cons, List.length_append]; omega⟩

theorem verified_seal5 (crc : List Nat → Nat) (rest : List Nat) (hl : 2 ≤ rest.length) :
    verified crc ((5 :: rest) ++ le32 (crc (5 :: rest))) = some (5 :: rest) := by
  have h4 : (le32 (crc (5 :: rest))).length = 4 := leBytes_length _ _
  have hlen : ((5 :: rest) ++ le32 (crc (5 :: rest))).length - 4 = (5 :: rest).length := by simp [h4]
  simp only [verified, List.cons_append]
  rw [← List.cons_append, hlen, List.take_left' rfl, List.drop_left' rfl]
  have : ¬ ((5 :: rest) ++ le32 (crc (5 :: rest))).length < 7 := by
    rw [List.length_append, h4, List.length_cons]; omega
  simp only [this, if_false, or_true, true_or, not_true_eq_false, if_true]

/-- **The version-5 (Grizzbit 2.1) chunk round trip, on bytes.** For 1 to 32768 samples that `validate` accepts and
every encoder choice meeting `Enc5.Ok` (a grid with mode 0 or 1, a positive finite scale and, with the offset flag,
a finite offset; any indices in a fixed-predictor or LPC stream; and no corrections, per-sample corrections, a table
per distinct index with exceptions, or exceptions only, every side stream fixed or LPC), decoding the sealed bytes
gives the samples back, bit for bit. It holds for every checksum function and every grid-value function. -/
theorem chunk5_roundtrip (crc : List Nat → Nat) (gv : Grid → Word → Word) (xs : List Word) (e : Enc5)
    (hn : 0 < xs.length ∧ xs.length ≤ 32768) (hv : ∀ x ∈ xs, valid x = true) (he : e.Ok gv xs) :
    decode5 crc gv (encode5 crc gv xs e) = some xs := by
  obtain ⟨rest, hb, hl⟩ := encBody5_head gv xs e
  unfold decode5 encode5
  rw [hb, verified_seal5 crc rest hl, ← hb]
  simp only [decBody5_encBody5 gv xs e hn he, List.all_eq_true.mpr hv, if_true]

/-- **A checksum mismatch is rejected** in version 5 as in the other versions. -/
theorem checksum_mismatch5 (crc : List Nat → Nat) (gv : Grid → Word → Word) (body tail : List Nat)
    (ht : tail.length = 4) (h : le32 (crc body) ≠ tail) : decode5 crc gv (body ++ tail) = none := by
  have hv : verified crc (body ++ tail) = none := by
    unfold verified
    split
    · rfl
    · have hlen : (body ++ tail).length - 4 = body.length := by simp [ht]
      rw [hlen, List.take_left' rfl, List.drop_left' rfl]
      simp [h]
  simp [decode5, hv]

/-- **Every sample `decode5` returns passes `validate`**, whatever the bytes. -/
theorem decode5_valid (crc : List Nat → Nat) (gv : Grid → Word → Word) (e : List Nat) (xs : List Word)
    (h : decode5 crc gv e = some xs) : ∀ x ∈ xs, valid x = true := by
  unfold decode5 at h
  split at h
  · cases h
  · split at h
    · cases h
    · split at h
      · cases h; exact List.all_eq_true.mp ‹_›
      · cases h

/-! ## Rejections the format requires -/

/-- Flags with any of bits 3–7 set are rejected. -/
theorem decBody5_bad_flags (gv : Grid → Word → Word) (n flags : Nat) (rest : List Nat) (hn : n < 2 ^ 64)
    (hn' : 0 < n ∧ n ≤ 32768) (h : 8 ≤ flags) : decBody5 gv (5 :: 1 :: (putVarint n ++ flags :: rest)) = none := by
  simp only [decBody5, show ¬ ((5 : Nat) ≠ 5 ∨ (1 : Nat) ≠ 1) by simp, if_false, getVarint_putVarint _ _ hn,
    if_neg (show ¬ (n = 0 ∨ 32768 < n) by omega), if_pos h]

/-- Without corrections, no byte may follow the index stream. -/
theorem decFix_trailing (gv : Grid → Word → Word) (g : Grid) (n : Nat) (ks : List Word) (rest : List Nat)
    (h : rest ≠ []) : decFix gv g n ks 0 rest = none := by
  simp [decFix, h]

/-- The exceptions-only mode needs at least one exception. -/
theorem decFix_no_exceptions (gv : Grid → Word → Word) (g : Grid) (n : Nat) (ks cs : List Word) (rest r : List Nat)
    (h : readExc n rest = some ([], cs, r)) : decFix gv g n ks 3 rest = none := by
  simp [decFix, h]

/-- An exception count above `n` is rejected. -/
theorem readExc_count (n m : Nat) (rest : List Nat) (hm : m < 2 ^ 64) (h : n < m) :
    readExc n (putVarint m ++ rest) = none := by
  simp [readExc, getVarint_putVarint _ _ hm, h]

/-- A negative gap, or a gap that puts a position at or past `n`, is rejected. -/
theorem posFromGaps_bad (n next : Nat) (g : Word) (gs : List Word) (h : g.msb = true ∨ n ≤ next + g.toNat) :
    posFromGaps n next (g :: gs) = none := by
  rcases h with h | h <;> simp [posFromGaps, h]

end Morlet.ChunkV5
