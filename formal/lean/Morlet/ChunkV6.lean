import Morlet.Lpc

/-! # Version-6 chunks: float32 codings (issue #751, step 3)

`crates/grizzbit/src/f32k.rs`: `decode_body`, `ord32`, `from_ord32`, `check_runs`, and the layouts `encode_signmag`
and `encode_grid` write (`docs/chunk-format.md`, "Version 6"). The checksum and `verified` are those of
`Morlet.Chunk`; streams may use the LPC predictor (`Morlet.Lpc`), except the sign-run stream.

Samples are float32 bit patterns `BitVec 32`. Two float operations are parameters, as the grid value is in
`Morlet.Chunk`, and every theorem holds for every value of them:
- `gv6 offset scale k`: `(offset + k as f64 * scale) as f32`, the same on both sides (`grid_value`);
- `wid y`: `y as f64`, the widening to the float64 pattern that is returned and validated.

The encoder's grid fit and its choice between the kinds are not modelled. -/
namespace Morlet.ChunkV6
open Morlet.Bitstream Morlet.BitWriter Morlet.Codec Morlet.Chunk Morlet.Lpc

abbrev W32 := BitVec 32

/-! ## Float32 integers -/

/-- `ord32`: `b` when the sign bit is clear, `-(b & 0x7fffffff) - 1` when set, as an `i64`. -/
def ord32 (y : W32) : Word :=
  if y.msb then -((y.zeroExtend 64) &&& 0x7fffffff) - 1 else y.zeroExtend 64

/-- `from_ord32`: the inverse, `none` outside `-2^31..2^31-1`. -/
def fromOrd32 (o : Word) : Option W32 :=
  if o.slt 0 then
    if (-(o + 1)).ule 0x7fffffff then some ((-(o + 1)).truncate 32 ||| 0x80000000) else none
  else if o.ule 0x7fffffff then some (o.truncate 32) else none

/-- The magnitude `encode_signmag` stores: the bit pattern without its sign. -/
def mag (y : W32) : Word := (y.zeroExtend 64) &&& 0x7fffffff

/-- `f32::from_bits(m as u32 | sign << 31)`. -/
def withSign (m : Word) (neg : Bool) : W32 := m.truncate 32 ||| (if neg then 0x80000000 else 0)

/-! ## Sign runs -/

/-- The run lengths `encode_signmag` computes, starting from sign `b` with a run of `k` so far. -/
def runsFrom (b : Bool) (k : Nat) : List Bool → List Nat
  | [] => [k]
  | c :: cs => if c = b then runsFrom b (k + 1) cs else k :: runsFrom c 1 cs

/-- The signs of runs of the given lengths, alternating from `neg`. -/
def expand (neg : Bool) : List Nat → List Bool
  | [] => []
  | r :: rs => List.replicate r neg ++ expand (!neg) rs

/-- `check_runs`: every length at least 1 (as a signed `i64`) and the lengths summing to exactly `left`. -/
def checkRuns : Nat → List Word → Bool
  | left, [] => left == 0
  | left, l :: ls => !l.msb && 1 ≤ l.toNat && l.toNat ≤ left && checkRuns (left - l.toNat) ls

/-! ## The decoder -/

/-- The corrected grid values: `ord32(g).checked_add(c).and_then(from_ord32)` for each sample. -/
def corr6 (gv6 : Word → Word → Word → W32) (offset scale : Word) : List Word → List Word → Option (List W32)
  | k :: ks, c :: cs =>
    let g := ord32 (gv6 offset scale k)
    if BitVec.saddOverflow g c then none else
    match fromOrd32 (g + c), corr6 gv6 offset scale ks cs with
    | some y, some ys => some (y :: ys)
    | _, _ => none
  | _, _ => some []

/-- Kind 1 after `n`: offset, scale, the length-prefixed index stream, `has_fix`, the corrections. -/
def decGrid6 (gv6 : Word → Word → Word → W32) (n : Nat) (rest : List Nat) : Option (List W32) :=
  if rest.length < 16 then none else
  let offset := leWord (rest.take 8)
  let scale := leWord ((rest.drop 8).take 8)
  if ¬ (finite offset = true ∧ scaleOk scale = true) then none else
  match getVarint (rest.drop 16) with
  | none => none
  | some (len, rest) =>
    if rest.length < len then none else
    match decIntsL true n (rest.take len) with
    | none => none
    | some ks =>
      match rest.drop len with
      | [] => none
      | hasFix :: rest =>
        if hasFix = 0 then (if rest = [] then some (ks.map (gv6 offset scale)) else none)
        else if hasFix = 1 then
          match decIntsL true n rest with
          | none => none
          | some cs => corr6 gv6 offset scale ks cs
        else none

/-- Kind 3 after `n`: the first sign, the run count, the length-prefixed magnitude stream, the run stream. -/
def decSignMag (n : Nat) : List Nat → Option (List W32)
  | [] => none
  | first :: rest =>
    if 1 < first then none else
    match getVarint rest with
    | none => none
    | some (r, rest) =>
      if r = 0 ∨ n < r then none else
      match getVarint rest with
      | none => none
      | some (len, rest) =>
        if rest.length < len then none else
        match decIntsL true n (rest.take len) with
        | none => none
        | some ms =>
          if ¬ ms.all (·.ule 0x7fffffff) then none else
          let lengths := if 1 < r then decIntsL false r (rest.drop len)
            else if rest.drop len = [] then some [BitVec.ofNat 64 n] else none
          match lengths with
          | none => none
          | some ls =>
            if checkRuns n ls then
              some (List.zipWith withSign ms (expand (first = 1) (ls.map BitVec.toNat)))
            else none

/-- `decode_body` of `f32k` for a version-6 body, then the widening. -/
def decBody6 (gv6 : Word → Word → Word → W32) (wid : W32 → Word) : List Nat → Option (List Word)
  | v :: kind :: rest =>
    if v ≠ 6 then none else
    match getVarint rest with
    | none => none
    | some (n, rest) =>
      if n = 0 ∨ 32768 < n then none else
      if kind = 1 then (decGrid6 gv6 n rest).map (·.map wid)
      else if kind = 3 then (decSignMag n rest).map (·.map wid)
      else none
  | _ => none

/-- `decode` for version 6: the checksum, the body, then `validate` on every (widened) sample. -/
def decode6 (crc : List Nat → Nat) (gv6 : Word → Word → Word → W32) (wid : W32 → Word) (e : List Nat) :
    Option (List Word) :=
  match verified crc e with
  | none => none
  | some body =>
    match decBody6 gv6 wid body with
    | none => none
    | some xs => if xs.all valid then some xs else none

/-! ## The encoder -/

/-- A stream that may use LPC: fixed predictors or an LPC predictor. -/
inductive AnyStream
  | fixed (s : Stream)
  | lpc (s : LpcStream)

def AnyStream.enc : AnyStream → List Word → List Nat
  | .fixed s => encInts s
  | .lpc s => encLpc s

def AnyStream.Ok : AnyStream → List Word → Prop
  | .fixed s => s.Ok
  | .lpc s => s.Ok

/-- The encoder's choice of kind: a float32 grid (offset, scale, indices, their stream, the correction stream if
any) or sign and magnitude (the magnitude stream, and the run stream, used when there is more than one run). -/
inductive Enc6
  | grid (offset scale : Word) (ks : List Word) (sk : AnyStream) (fix : Option AnyStream)
  | signmag (ms : AnyStream) (rs : Stream)

/-- The corrections `encode_grid` stores: `ord32(x) - ord32(g)`. -/
def corrections6 (gv6 : Word → Word → Word → W32) (offset scale : Word) (ys : List W32) (ks : List Word) :
    List Word :=
  List.zipWith (fun y k => ord32 y - ord32 (gv6 offset scale k)) ys ks

/-- The bytes after the index stream: `has_fix` 0, or 1 and the correction stream. -/
def fixBytes (gv6 : Word → Word → Word → W32) (offset scale : Word) (ys : List W32) (ks : List Word) :
    Option AnyStream → List Nat
  | none => [0]
  | some f => 1 :: f.enc (corrections6 gv6 offset scale ys ks)

def signs (ys : List W32) : List Bool := ys.map (·.msb)

/-- The sign runs of non-empty samples, as `encode_signmag` counts them. -/
def sampleRuns (ys : List W32) : List Nat :=
  match signs ys with
  | [] => []
  | b :: bs => runsFrom b 1 bs

def encBody6 (gv6 : Word → Word → Word → W32) (ys : List W32) : Enc6 → List Nat
  | .grid offset scale ks sk fix =>
    let idx := sk.enc ks
    [6, 1] ++ putVarint ys.length ++ le64 offset ++ le64 scale ++ putVarint idx.length ++ idx ++
      fixBytes gv6 offset scale ys ks fix
  | .signmag ms rs =>
    let first := (signs ys).headD false
    let runs := sampleRuns ys
    let mstream := ms.enc (ys.map mag)
    [6, 3] ++ putVarint ys.length ++ [if first then 1 else 0] ++ putVarint runs.length ++
      putVarint mstream.length ++ mstream ++
      (if 1 < runs.length then encInts rs (runs.map (BitVec.ofNat 64)) else [])

def encode6 (crc : List Nat → Nat) (gv6 : Word → Word → Word → W32) (ys : List W32) (e : Enc6) : List Nat :=
  encBody6 gv6 ys e ++ le32 (crc (encBody6 gv6 ys e))

def Enc6.Ok (gv6 : Word → Word → Word → W32) (ys : List W32) : Enc6 → Prop
  | .grid offset scale ks sk fix =>
    finite offset = true ∧ scaleOk scale = true ∧ ks.length = ys.length ∧ sk.Ok ks ∧
      (sk.enc ks).length < 2 ^ 64 ∧
      match fix with
      | none => ks.map (gv6 offset scale) = ys
      | some f => f.Ok (corrections6 gv6 offset scale ys ks)
  | .signmag ms rs =>
    ms.Ok (ys.map mag) ∧ (ms.enc (ys.map mag)).length < 2 ^ 64 ∧
      (1 < (sampleRuns ys).length → rs.Ok ((sampleRuns ys).map (BitVec.ofNat 64)))

/-! ## Lemmas -/

/-- The float32 bit facts, for all 2^32 patterns: `ord32`'s sign, `from_ord32` inverting it, the correction sum not
overflowing `i64`, and sign and magnitude restoring the pattern. One `bv_decide` proof. -/
theorem f32_bits (y g : W32) :
    (ord32 y).slt 0 = y.msb ∧
    (y.msb = true → (-(ord32 y + 1)).ule 0x7fffffff = true ∧ ((-(ord32 y + 1)).truncate 32 ||| 0x80000000) = y) ∧
    (y.msb = false → (ord32 y).ule 0x7fffffff = true ∧ (ord32 y).truncate 32 = y) ∧
    BitVec.saddOverflow (ord32 g) (ord32 y - ord32 g) = false ∧
    (mag y).ule 0x7fffffff = true ∧ withSign (mag y) y.msb = y := by
  unfold ord32 mag withSign
  unfold Word at *
  bv_decide

theorem fromOrd32_ord32 (y : W32) : fromOrd32 (ord32 y) = some y := by
  obtain ⟨h1, h2, h3, -⟩ := f32_bits y y
  unfold fromOrd32
  cases hm : y.msb
  · obtain ⟨a, b⟩ := h3 hm
    rw [h1, hm]; simp only [Bool.false_eq_true, if_false, a, if_true, b]
  · obtain ⟨a, b⟩ := h2 hm
    rw [h1, hm]; simp only [if_true, a, b]

theorem corr6_corrections (gv6 : Word → Word → Word → W32) (offset scale : Word) :
    ∀ (ys : List W32) (ks : List Word), ks.length = ys.length →
      corr6 gv6 offset scale ks (corrections6 gv6 offset scale ys ks) = some ys := by
  intro ys
  induction ys with
  | nil => intro ks h; cases ks <;> simp_all [corr6]
  | cons y ys ih =>
    intro ks h
    cases ks with
    | nil => simp at h
    | cons k ks =>
      have ho := (f32_bits y (gv6 offset scale k)).2.2.2.1
      simp only [corrections6, List.zipWith_cons_cons, corr6, ho, if_false, Bool.false_eq_true,
        residual_inverse, fromOrd32_ord32] at *
      rw [ih ks (by simpa using h)]

theorem expand_runsFrom (l : List Bool) : ∀ b k, expand b (runsFrom b k l) = List.replicate k b ++ l := by
  induction l with
  | nil => intro b k; simp [runsFrom, expand]
  | cons c cs ih =>
    intro b k
    by_cases hc : c = b
    · subst hc; simp [runsFrom, ih, List.replicate_succ']
    · have : c = !b := by cases b <;> cases c <;> simp_all
      subst this
      simp only [runsFrom, hc, if_false, expand, ih]
      simp

theorem runsFrom_spec (l : List Bool) : ∀ b k, 1 ≤ k →
    (∀ r ∈ runsFrom b k l, 1 ≤ r ∧ r ≤ k + l.length) ∧ (runsFrom b k l).sum = k + l.length ∧
      1 ≤ (runsFrom b k l).length ∧ (runsFrom b k l).length ≤ l.length + 1 := by
  induction l with
  | nil => intro b k hk; simp [runsFrom]; omega
  | cons c cs ih =>
    intro b k hk
    by_cases hc : c = b
    · obtain ⟨h1, h2, h3, h4⟩ := ih b (k + 1) (by omega)
      simp only [runsFrom, hc, if_true, List.length_cons]
      refine ⟨fun r hr => ?_, by omega, h3, by omega⟩
      have := h1 r hr; omega
    · obtain ⟨h1, h2, h3, h4⟩ := ih c 1 (by omega)
      simp only [runsFrom, hc, if_false, List.length_cons, List.sum_cons, List.mem_cons]
      refine ⟨fun r hr => ?_, by omega, by omega, by omega⟩
      rcases hr with rfl | hr
      · omega
      · have := h1 r hr; omega

theorem checkRuns_ofNat (rs : List Nat) : ∀ left, (∀ r ∈ rs, 1 ≤ r ∧ r < 2 ^ 63) → rs.sum = left →
    checkRuns left (rs.map (BitVec.ofNat 64)) = true := by
  induction rs with
  | nil => intro left _ h; simp [checkRuns] at *; omega
  | cons r rs ih =>
    intro left hr hs
    obtain ⟨r1, r2⟩ := hr r List.mem_cons_self
    have ht : (BitVec.ofNat 64 r).toNat = r := by simp; omega
    have hm : (BitVec.ofNat 64 r).msb = false := by
      rw [BitVec.msb_eq_decide, ht]; simp; omega
    simp only [List.map_cons, checkRuns, hm, ht, Bool.not_false, Bool.true_and]
    simp only [List.sum_cons] at hs
    rw [ih (left - r) (fun q hq => hr q (List.mem_cons_of_mem _ hq)) (by omega)]
    simp; omega

theorem any_roundtrip (a : AnyStream) (xs : List Word) (h : a.Ok xs) :
    decIntsL true xs.length (a.enc xs) = some xs := by
  cases a with
  | fixed s => exact ints_roundtrip_lpc true s xs h
  | lpc s => exact lpc_roundtrip s xs h

theorem zip_withSign (ys : List W32) : List.zipWith withSign (ys.map mag) (signs ys) = ys := by
  induction ys with
  | nil => rfl
  | cons y ys ih =>
    simp only [signs, List.map_cons, List.zipWith_cons_cons] at *
    rw [(f32_bits y y).2.2.2.2.2, ih]

theorem signs_length (ys : List W32) : (signs ys).length = ys.length := by simp [signs]

theorem map_toNat_ofNat (rs : List Nat) (h : ∀ r ∈ rs, r < 2 ^ 64) :
    (rs.map (BitVec.ofNat 64)).map BitVec.toNat = rs := by
  induction rs with
  | nil => rfl
  | cons r rs ih =>
    simp only [List.map_cons, BitVec.toNat_ofNat, Nat.mod_eq_of_lt (h r List.mem_cons_self),
      ih (fun q hq => h q (List.mem_cons_of_mem _ hq))]

/-- The grid kind after the sample count: offset, scale, the index stream and the corrections. -/
theorem decGrid6_enc (gv6 : Word → Word → Word → W32) (ys : List W32) (offset scale : Word) (ks : List Word)
    (sk : AnyStream) (fix : Option AnyStream) (h : (Enc6.grid offset scale ks sk fix).Ok gv6 ys) :
    decGrid6 gv6 ys.length (le64 offset ++ (le64 scale ++ (putVarint (sk.enc ks).length ++ (sk.enc ks ++
      fixBytes gv6 offset scale ys ks fix)))) = some ys := by
  obtain ⟨hf, hs, hk, hsk, hlen, hfix⟩ := h
  have hi := any_roundtrip sk ks hsk
  rw [hk] at hi
  have hl8 : (le64 offset).length = 8 := leBytes_length _ _
  have hs8 : (le64 scale).length = 8 := leBytes_length _ _
  have h16 : (le64 offset ++ le64 scale).length = 16 := by simp [hl8, hs8]
  unfold decGrid6
  rw [if_neg (by simp only [List.length_append, hl8, hs8]; omega), List.take_left' hl8, List.drop_left' hl8,
    List.take_left' hs8, ← List.append_assoc, List.drop_left' h16, leWord_le64, leWord_le64]
  simp only [hf, hs, and_self, not_true_eq_false, if_false, getVarint_putVarint _ _ hlen]
  rw [if_neg (by simp), List.take_left' rfl, List.drop_left' rfl, hi]
  cases fix with
  | none => simpa [fixBytes] using hfix
  | some f =>
    have hc := any_roundtrip f _ hfix
    have hcl : (corrections6 gv6 offset scale ys ks).length = ys.length := by
      simp [corrections6, hk]
    rw [hcl] at hc
    simp only [fixBytes, if_neg (show (1 : Nat) ≠ 0 by decide), if_true, hc]
    exact corr6_corrections gv6 offset scale ys ks hk

/-- The sign and magnitude kind after the sample count. -/
theorem decSignMag_enc (ys : List W32) (ms : AnyStream) (rs : Stream) (hn : 0 < ys.length ∧ ys.length ≤ 32768)
    (h : (Enc6.signmag ms rs).Ok gv6 ys) :
    decSignMag ys.length ([if (signs ys).headD false then 1 else 0] ++ (putVarint (sampleRuns ys).length ++
      (putVarint (ms.enc (ys.map mag)).length ++ (ms.enc (ys.map mag) ++
        (if 1 < (sampleRuns ys).length then encInts rs ((sampleRuns ys).map (BitVec.ofNat 64)) else []))))) =
      some ys := by
  obtain ⟨hms, hlen, hrs⟩ := h
  obtain ⟨y, ys', rfl⟩ : ∃ y ys', ys = y :: ys' := by
    cases ys with
    | nil => simp at hn
    | cons y ys' => exact ⟨y, ys', rfl⟩
  have hsr : sampleRuns (y :: ys') = runsFrom y.msb 1 (signs ys') := rfl
  have hhd : (signs (y :: ys')).headD false = y.msb := rfl
  obtain ⟨hr1, hr2, hr3, hr4⟩ := runsFrom_spec (signs ys') y.msb 1 (Nat.le_refl 1)
  rw [signs_length] at hr1 hr2 hr4
  rw [hsr] at hrs ⊢
  rw [hhd]
  have hm := any_roundtrip ms _ hms
  rw [List.length_map] at hm
  have hmall : ((y :: ys').map mag).all (·.ule 0x7fffffff) = true :=
    List.all_eq_true.mpr fun m hmM => by
      simp only [List.mem_map] at hmM
      obtain ⟨z, _, rfl⟩ := hmM
      exact (f32_bits z z).2.2.2.2.1
  have hlen' : (y :: ys').length = ys'.length + 1 := rfl
  have hdec : decide ((if y.msb = true then 1 else 0) = 1) = y.msb := by cases y.msb <;> rfl
  have hfirst : ¬ 1 < (if y.msb = true then 1 else 0) := by split <;> omega
  have hlt : ∀ r ∈ runsFrom y.msb 1 (signs ys'), r < 2 ^ 64 := fun r hr => by
    have := hr1 r hr; omega
  have hck : checkRuns (y :: ys').length ((runsFrom y.msb 1 (signs ys')).map (BitVec.ofNat 64)) = true :=
    checkRuns_ofNat _ _ (fun r hr => by have := hr1 r hr; omega) (by rw [hr2, hlen']; omega)
  have hexp : expand y.msb ((runsFrom y.msb 1 (signs ys')).map (BitVec.ofNat 64) |>.map BitVec.toNat) =
      signs (y :: ys') := by
    rw [map_toNat_ofNat _ hlt, expand_runsFrom]; rfl
  simp only [List.cons_append, List.nil_append, decSignMag, if_neg hfirst,
    getVarint_putVarint _ _ (show (runsFrom y.msb 1 (signs ys')).length < 2 ^ 64 by omega),
    getVarint_putVarint _ _ hlen]
  rw [if_neg (by rw [hlen']; omega), if_neg (by simp), List.take_left' rfl, List.drop_left' rfl, hm]
  simp only [hmall, not_true_eq_false, if_false]
  by_cases h1 : 1 < (runsFrom y.msb 1 (signs ys')).length
  · have hr := ints_roundtrip_lpc false rs _ (hrs h1)
    rw [List.length_map] at hr
    simp only [h1, if_true, hr, hck, hdec]
    rw [hexp, zip_withSign]
  · have hone : (runsFrom y.msb 1 (signs ys')).length = 1 := by omega
    obtain ⟨r, hr⟩ : ∃ r, runsFrom y.msb 1 (signs ys') = [r] := by
      match hq : runsFrom y.msb 1 (signs ys'), hone with
      | [r], _ => exact ⟨r, rfl⟩
    have hrn : r = (y :: ys').length := by rw [hr] at hr2; simp at hr2; rw [hlen']; omega
    rw [hr] at hck hexp
    simp only [List.map_cons, List.map_nil] at hck hexp
    rw [← hrn] at hck
    simp only [h1, if_false, if_true, List.map_cons, List.map_nil, ← hrn, hck, hdec]
    rw [hexp, ← List.map_cons, zip_withSign]

theorem decBody6_encBody6 (gv6 : Word → Word → Word → W32) (wid : W32 → Word) (ys : List W32) (e : Enc6)
    (hn : 0 < ys.length ∧ ys.length ≤ 32768) (he : e.Ok gv6 ys) :
    decBody6 gv6 wid (encBody6 gv6 ys e) = some (ys.map wid) := by
  have hx : ¬ (ys.length = 0 ∨ 32768 < ys.length) := by omega
  cases e with
  | grid offset scale ks sk fix =>
    simp only [encBody6, List.cons_append, List.nil_append, List.append_assoc, decBody6,
      getVarint_putVarint _ _ (show ys.length < 2 ^ 64 by omega), if_neg hx, if_true,
      show (6 : Nat) ≠ 6 ↔ False from ⟨fun h => h rfl, False.elim⟩, if_false]
    rw [decGrid6_enc gv6 ys offset scale ks sk fix he]
    rfl
  | signmag ms rs =>
    simp only [encBody6, List.cons_append, List.nil_append, List.append_assoc, decBody6,
      getVarint_putVarint _ _ (show ys.length < 2 ^ 64 by omega), if_neg hx,
      show (6 : Nat) ≠ 6 ↔ False from ⟨fun h => h rfl, False.elim⟩, if_false,
      show (3 : Nat) ≠ 1 by decide, if_true]
    have := decSignMag_enc (gv6 := gv6) ys ms rs hn he
    simp only [List.cons_append, List.nil_append] at this
    rw [this]
    rfl

theorem encBody6_head (gv6 : Word → Word → Word → W32) (ys : List W32) (e : Enc6) :
    ∃ rest, encBody6 gv6 ys e = 6 :: rest ∧ 2 ≤ rest.length := by
  have hp := putVarint_ne_nil ys.length
  have hp' : 1 ≤ (putVarint ys.length).length := by
    cases h : putVarint ys.length with
    | nil => exact absurd h hp
    | cons _ _ => simp
  cases e with
  | grid offset scale ks sk fix =>
    simp only [encBody6, List.cons_append, List.nil_append]
    exact ⟨_, rfl, by simp only [List.length_cons, List.length_append]; omega⟩
  | signmag ms rs =>
    simp only [encBody6, List.cons_append, List.nil_append]
    exact ⟨_, rfl, by simp only [List.length_cons, List.length_append]; omega⟩

theorem verified_seal6 (crc : List Nat → Nat) (rest : List Nat) (hl : 2 ≤ rest.length) :
    verified crc ((6 :: rest) ++ le32 (crc (6 :: rest))) = some (6 :: rest) := by
  have h4 : (le32 (crc (6 :: rest))).length = 4 := leBytes_length _ _
  have hlen : ((6 :: rest) ++ le32 (crc (6 :: rest))).length - 4 = (6 :: rest).length := by simp [h4]
  simp only [verified, List.cons_append]
  rw [← List.cons_append, hlen, List.take_left' rfl, List.drop_left' rfl]
  have : ¬ ((6 :: rest) ++ le32 (crc (6 :: rest))).length < 7 := by
    rw [List.length_append, h4, List.length_cons]; omega
  simp only [this, if_false, or_true, not_true_eq_false, if_true]

/-- **The version-6 chunk round trip, on bytes.** For 1 to 32768 float32 samples whose widened values `validate`
accepts, and every encoder choice meeting `Enc6.Ok` (a float32 grid with any finite offset, positive scale and
indices, with or without corrections, or sign and magnitude; every stream with a fixed or an LPC predictor, the run
stream with a fixed one), decoding the sealed bytes gives the widened samples back, bit for bit. It holds for every
checksum function, grid-value function and widening function. -/
theorem chunk6_roundtrip (crc : List Nat → Nat) (gv6 : Word → Word → Word → W32) (wid : W32 → Word)
    (ys : List W32) (e : Enc6) (hn : 0 < ys.length ∧ ys.length ≤ 32768) (hv : ∀ y ∈ ys, valid (wid y) = true)
    (he : e.Ok gv6 ys) : decode6 crc gv6 wid (encode6 crc gv6 ys e) = some (ys.map wid) := by
  obtain ⟨rest, hb, hl⟩ := encBody6_head gv6 ys e
  have hall : (ys.map wid).all valid = true :=
    List.all_eq_true.mpr fun x hx => by
      simp only [List.mem_map] at hx; obtain ⟨y, hy, rfl⟩ := hx; exact hv y hy
  unfold decode6 encode6
  rw [hb, verified_seal6 crc rest hl, ← hb]
  simp only [decBody6_encBody6 gv6 wid ys e hn he, hall, if_true]

/-- **A checksum mismatch is rejected** in version 6 as in versions 2 and 3. -/
theorem checksum_mismatch6 (crc : List Nat → Nat) (gv6 : Word → Word → Word → W32) (wid : W32 → Word)
    (body tail : List Nat) (ht : tail.length = 4) (h : le32 (crc body) ≠ tail) :
    decode6 crc gv6 wid (body ++ tail) = none := by
  have hv : verified crc (body ++ tail) = none := by
    unfold verified
    split
    · rfl
    · have hlen : (body ++ tail).length - 4 = body.length := by simp [ht]
      rw [hlen, List.take_left' rfl, List.drop_left' rfl]
      simp [h]
  simp [decode6, hv]

/-- **Every sample `decode6` returns passes `validate`**, whatever the bytes. -/
theorem decode6_valid (crc : List Nat → Nat) (gv6 : Word → Word → Word → W32) (wid : W32 → Word) (e : List Nat)
    (xs : List Word) (h : decode6 crc gv6 wid e = some xs) : ∀ x ∈ xs, valid x = true := by
  unfold decode6 at h
  split at h
  · cases h
  · split at h
    · cases h
    · split at h
      · cases h; exact List.all_eq_true.mp ‹_›
      · cases h

/-- **Corruption that keeps the checksum is still caught where the format forbids it**: a kind other than 1 or 3, a
sign byte above 1, sign runs that do not cover the samples exactly, and a correction leaving the float32 range are
each rejected. -/
theorem decBody6_bad_kind (gv6 : Word → Word → Word → W32) (wid : W32 → Word) (kind : Nat) (rest : List Nat)
    (hk : kind ≠ 1 ∧ kind ≠ 3) : decBody6 gv6 wid (6 :: kind :: rest) = none := by
  simp only [decBody6, show ¬ ((6 : Nat) ≠ 6) from fun h => h rfl, if_false, if_neg hk.1, if_neg hk.2]
  split <;> simp

theorem decSignMag_bad_sign (n first : Nat) (rest : List Nat) (h : 1 < first) : decSignMag n (first :: rest) = none := by
  simp [decSignMag, h]

theorem checkRuns_sum (left : Nat) (ls : List Word) (h : checkRuns left ls = true) :
    (ls.map BitVec.toNat).sum = left ∧ ∀ l ∈ ls, 1 ≤ l.toNat := by
  induction ls generalizing left with
  | nil => simp [checkRuns] at h; simp [h]
  | cons l ls ih =>
    simp only [checkRuns, Bool.and_eq_true, Bool.not_eq_true', decide_eq_true_eq] at h
    obtain ⟨⟨⟨_, h1⟩, h2⟩, h3⟩ := h
    obtain ⟨ih1, ih2⟩ := ih _ h3
    refine ⟨by simp only [List.map_cons, List.sum_cons, ih1]; omega, fun q hq => ?_⟩
    rcases List.mem_cons.mp hq with rfl | hq
    · exact h1
    · exact ih2 q hq

/-- A correction that takes a grid value outside the float32 range, or overflows `i64`, is rejected. -/
theorem corr6_out_of_range (gv6 : Word → Word → Word → W32) (offset scale k c : Word) (ks cs : List Word)
    (h : BitVec.saddOverflow (ord32 (gv6 offset scale k)) c = true ∨
      fromOrd32 (ord32 (gv6 offset scale k) + c) = none) :
    corr6 gv6 offset scale (k :: ks) (c :: cs) = none := by
  rcases h with h | h
  · simp [corr6, h]
  · simp [corr6, h]

end Morlet.ChunkV6
