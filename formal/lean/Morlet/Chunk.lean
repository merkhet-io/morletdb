import Morlet.BitWriter
import Morlet.Codec

/-! # Grizzbit 1 chunks, byte for byte (issue #751, step 2)

Chunk format versions 2 and 3 (`docs/chunk-format.md`), modelled on `crates/grizzbit/src/lib.rs`: `verified`,
`decode_verified`, `decode_stream` with the fixed predictors, `seal` and the layout `encode_body` writes.

What is modelled and what is a parameter:
- **Bytes** are numbers below 256, as in `Bitstream`; sample words are `Word` (`BitVec 64`), the float64 bit patterns.
- **The checksum** is any function `crc` from bytes to a number, written as 4 little-endian bytes. The round trip holds
  for every such function; `checksum_mismatch` says a chunk whose stored 4 bytes differ from those of `crc` over the
  rest is rejected. How good CRC-32C is at detecting errors is not part of any statement here.
- **Grid values** `k · scale`, `k / scale` and `offset + ...` are float64 arithmetic, which this file does not model:
  they are any function `gv` of the grid header and the index, the same for the encoder and the decoder. Rust's
  encoder and decoder both call `Grid::value`, so the corrections restore the samples whatever it computes.
- **Sample validation** (`validate`: finite and within ±1e9) is modelled on bits: the magnitude bits are at most those
  of 1e9 (`0x41cdcd6500000000`). For non-negative doubles the bit order is the numeric order, with infinity and every
  NaN above all finite values, so this is exactly Rust's `!v.is_finite() || v.abs() > 1e9` negated.
- **The encoder's choices** (kind, predictor order, partition order, each partition's Rice parameter or escape width,
  grid mode, scale, offset, indices, whether corrections are stored) are inputs: the round trip holds for every choice
  meeting `Enc.Ok`, so it covers whatever the search in `encode_body` picks. The search and the grid fit are not
  modelled.

Versions 5 and 6 are modelled in `Morlet/ChunkV5.lean` and `Morlet/ChunkV6.lean`; the version dispatch is #751
step 5. `decode` here returns `none` for them, which is not a claim about Rust (Rust decodes them). -/
namespace Morlet.Chunk
open Morlet.Bitstream Morlet.BitWriter Morlet.Codec

/-! ## Fixed predictors and integer streams -/

/-- `predict(x, i, order)`, newest value first: the order used is `min(order, i)`, with `i` the number of earlier
values (`(h.take order).length`, which is that minimum without walking the whole history). Signed 64-bit wrapping
arithmetic is `BitVec 64` arithmetic. -/
def fixedPredict (order : Nat) (h : List Word) : Word :=
  match (h.take order).length, h with
  | 0, _ => 0
  | 1, a :: _ => a
  | 2, a :: b :: _ => a * 2 - b
  | 3, a :: b :: c :: _ => (a - b) * 3 + c
  | _, a :: b :: c :: d :: _ => (a + c) * 4 - b * 6 - d
  | _, _ => 0

/-- `decode_ints`: a stream of `n` integers, read as `decode_stream` reads a non-LPC stream, then the residuals
(unzigzagged) added to the fixed prediction of the chosen order. -/
def decInts (n : Nat) (bytes : List Nat) : Option (List Word) :=
  match decStream n (bytesBits bytes) with
  | none => none
  | some (order, _, us) => some (decodeResiduals (fixedPredict order) [] (us.map (BitVec.ofNat 64)))

/-- Cut a list into consecutive pieces of the given lengths. -/
def splitBy {α : Type} : List Nat → List α → List (List α)
  | [], _ => []
  | c :: cs, l => l.take c :: splitBy cs (l.drop c)

/-- A stream's encoder choices: predictor order, partition order and, per partition, the Rice parameter and the
escape width (used only with the escape). -/
structure Stream where
  order : Nat
  porder : Nat
  params : List (Nat × Nat)

/-- The zigzagged residuals of `xs` under the fixed predictor of order `order`, as `u64` values. -/
def resid (order : Nat) (xs : List Word) : List Nat :=
  (encodeResiduals (fixedPredict order) [] xs).map BitVec.toNat

/-- The partitions: the residuals cut at `partition_bounds`, each with its parameters. -/
def Stream.parts (s : Stream) (xs : List Word) : List (Nat × Nat × List Nat) :=
  (s.params.zip (splitBy (partCounts xs.length s.porder) (resid s.order xs))).map fun p => (p.1.1, p.1.2, p.2)

/-- `encode_ints` for the given choices: the header and the partitions through the bit writer, then `finish`. -/
def encInts (s : Stream) (xs : List Word) : List Nat :=
  finish (run empty (.put s.order 3 :: .put s.porder 4 ::
    (s.parts xs).flatMap (fun p => partOps p.1 p.2.1 p.2.2)))

/-- The conditions the writer meets: the limits `decode_stream` checks, one parameter pair per partition, every
partition meeting `PartOk`, and no `u64::MAX` in a partition with `k = 0` (see `rice_noWrap`). -/
def Stream.Ok (s : Stream) (xs : List Word) : Prop :=
  s.order ≤ 4 ∧ s.porder ≤ 8 ∧ 0 < xs.length >>> s.porder ∧ s.params.length = 2 ^ s.porder ∧
    ∀ p ∈ s.parts xs, PartOk p.1 p.2.1 p.2.2 ∧ (p.1 = 0 → 2 ^ 64 - 1 ∉ p.2.2)

/-! ## Bytes -/

/-- `n` little-endian bytes of `v` (the low `8n` bits). -/
def leBytes (v : Nat) : Nat → List Nat
  | 0 => []
  | n + 1 => v % 256 :: leBytes (v / 256) n

/-- Little-endian bytes to a number. -/
def leNat : List Nat → Nat
  | [] => 0
  | b :: bs => b + 256 * leNat bs

def le64 (w : Word) : List Nat := leBytes w.toNat 8
def le32 (v : Nat) : List Nat := leBytes v 4

/-- `f64::from_le_bytes` on the bit pattern. -/
def leWord (bs : List Nat) : Word := BitVec.ofNat 64 (leNat bs)

/-- The raw kind: `n` little-endian words. -/
def decRaw : List Nat → Option (List Word)
  | [] => some []
  | b0 :: b1 :: b2 :: b3 :: b4 :: b5 :: b6 :: b7 :: rest =>
    (decRaw rest).map (leWord [b0, b1, b2, b3, b4, b5, b6, b7] :: ·)
  | _ => none

/-! ## Headers, validation and the checksum -/

/-- `is_finite` on the bit pattern: the exponent field is not all ones. -/
def finite (w : Word) : Bool := (w &&& 0x7fffffffffffffff).toNat < 0x7ff0000000000000

/-- `scale.is_finite() && scale > 0.0`: a positive finite double, including subnormals; `+0` and `-0` are not. -/
def scaleOk (w : Word) : Bool := 0 < w.toNat && w.toNat < 0x7ff0000000000000

/-- `validate` for one sample: finite and `|x| ≤ 1e9`. -/
def valid (w : Word) : Bool := (w &&& 0x7fffffffffffffff).toNat ≤ 0x41cdcd6500000000

/-- The grid header: mode byte, scale and, in version 3, the offset. -/
structure Grid where
  mode : Nat
  scale : Word
  offset : Option Word

/-- The grid kind after the header: `has_fix`, the index stream's length and bytes, and the corrections in every
remaining byte, or no byte at all without corrections. -/
def decGridTail (gv : Grid → Word → Word) (g : Grid) (n : Nat) : List Nat → Option (List Word)
  | [] => none
  | hasFix :: rest =>
    if 1 < hasFix then none else
    match getVarint rest with
    | none => none
    | some (len, rest) =>
      if rest.length < len then none else
      match decInts n (rest.take len) with
      | none => none
      | some ks =>
        if hasFix = 1 then
          (decInts n (rest.drop len)).map fun cs =>
            List.zipWith (fun k c => floatBitsFromOrdered (orderedBits (gv g k) + c)) ks cs
        else if rest.length = len then some (ks.map (gv g)) else none

/-- The grid kind after `n`: the mode byte, the scale and, in version 3, the offset, checked as Rust checks them
("grid header"), then `decGridTail`. -/
def decGrid (gv : Grid → Word → Word) (shifted : Bool) (n : Nat) : List Nat → Option (List Word)
  | [] => none
  | mode :: rest =>
    if rest.length < (if shifted then 16 else 8) then none else
    let g : Grid := ⟨mode, leWord (rest.take 8), if shifted then some (leWord ((rest.drop 8).take 8)) else none⟩
    if ¬ (mode ≤ 1 ∧ scaleOk g.scale = true ∧ g.offset.all finite = true) then none else
    decGridTail gv g n (rest.drop (if shifted then 16 else 8))

/-- `decode_verified` for versions 2 and 3: version and kind, the sample count `n` in 1..=32768, then the kind's body. -/
def decBody (gv : Grid → Word → Word) : List Nat → Option (List Word)
  | v :: kind :: rest =>
    match getVarint rest with
    | none => none
    | some (n, rest) =>
      if n = 0 ∨ 32768 < n then none else
      if v = 2 ∧ kind = 0 then (if rest.length = 8 * n then decRaw rest else none)
      else if v = 2 ∧ kind = 2 then (decInts n rest).map (·.map floatBitsFromOrdered)
      else if (v = 2 ∨ v = 3) ∧ kind = 1 then decGrid gv (v = 3) n rest
      else none
  | _ => none

/-- `verified`: a version Rust knows (2, 3, 5 or 6), at least 7 bytes, and the last 4 bytes equal to the checksum of
the others, little-endian. Returns the body. -/
def verified (crc : List Nat → Nat) (e : List Nat) : Option (List Nat) :=
  match e with
  | [] => none
  | v :: _ =>
    if ¬ (v = 2 ∨ v = 3 ∨ v = 5 ∨ v = 6) then none
    else if e.length < 7 then none
    else if le32 (crc (e.take (e.length - 4))) = e.drop (e.length - 4) then some (e.take (e.length - 4))
    else none

/-- `decode` for versions 2 and 3: the checksum first, then the body, then `validate` on every sample. -/
def decode (crc : List Nat → Nat) (gv : Grid → Word → Word) (e : List Nat) : Option (List Word) :=
  match verified crc e with
  | none => none
  | some body =>
    match decBody gv body with
    | none => none
    | some xs => if xs.all valid then some xs else none

/-! ## The encoder -/

/-- The encoder's choice of kind and, per kind, of streams and grid. `grid shifted mode scale offset ks sk fix`: version
3 when `shifted` (with `offset`), the indices `ks` coded with `sk`, and the corrections coded with `fix` if present. -/
inductive Enc
  | raw
  | float (s : Stream)
  | grid (shifted : Bool) (mode : Nat) (scale offset : Word) (ks : List Word) (sk : Stream) (fix : Option Stream)

def Enc.gridOf (shifted : Bool) (mode : Nat) (scale offset : Word) : Grid :=
  ⟨mode, scale, if shifted then some offset else none⟩

/-- The corrections `encode_body` stores: differences of order-preserving integers, wrapping. -/
def corrections (gv : Grid → Word → Word) (g : Grid) (xs ks : List Word) : List Word :=
  List.zipWith (fun x k => orderedBits x - orderedBits (gv g k)) xs ks

/-- The body `encode_body` writes for the given choices, before `seal`. -/
def encBody (gv : Grid → Word → Word) (xs : List Word) : Enc → List Nat
  | .raw => [2, 0] ++ putVarint xs.length ++ xs.flatMap le64
  | .float s => [2, 2] ++ putVarint xs.length ++ encInts s (xs.map orderedBits)
  | .grid shifted mode scale offset ks sk fix =>
    let g := Enc.gridOf shifted mode scale offset
    let idx := encInts sk ks
    [if shifted then 3 else 2, 1] ++ putVarint xs.length ++ [mode] ++ le64 scale ++
      (if shifted then le64 offset else []) ++
      match fix with
      | none => [0] ++ putVarint idx.length ++ idx
      | some fs => [1] ++ putVarint idx.length ++ idx ++ encInts fs (corrections gv g xs ks)

/-- `seal`: the body and its checksum, little-endian. -/
def encode (crc : List Nat → Nat) (gv : Grid → Word → Word) (xs : List Word) (e : Enc) : List Nat :=
  encBody gv xs e ++ le32 (crc (encBody gv xs e))

/-- The conditions on the choices. Without corrections, the grid must reproduce every sample; with them, nothing
is required of the grid. The index stream must be shorter than 2^64 bytes (its length is a `u64` varint). -/
def Enc.Ok (gv : Grid → Word → Word) (xs : List Word) : Enc → Prop
  | .raw => True
  | .float s => s.Ok (xs.map orderedBits)
  | .grid shifted mode scale offset ks sk fix =>
    let g := Enc.gridOf shifted mode scale offset
    mode ≤ 1 ∧ scaleOk scale = true ∧ (shifted = true → finite offset = true) ∧ ks.length = xs.length ∧
      sk.Ok ks ∧ (encInts sk ks).length < 2 ^ 64 ∧
      match fix with
      | none => ks.map (gv g) = xs
      | some fs => fs.Ok (corrections gv g xs ks)

/-! ## Lemmas: bytes, partitions, streams -/

theorem leNat_leBytes (n : Nat) : ∀ v, leNat (leBytes v n) = v % 256 ^ n := by
  induction n with
  | zero => intro v; simp [leBytes, leNat, Nat.mod_one]
  | succ n ih =>
    intro v
    simp only [leBytes, leNat, ih]
    rw [Nat.pow_succ, Nat.mul_comm (256 ^ n) 256, Nat.mod_mul]

theorem leBytes_length (v n : Nat) : (leBytes v n).length = n := by
  induction n generalizing v with
  | zero => rfl
  | succ n ih => simp [leBytes, ih]

theorem leWord_le64 (w : Word) : leWord (le64 w) = w := by
  apply BitVec.eq_of_toNat_eq
  simp only [leWord, le64, leNat_leBytes, BitVec.toNat_ofNat]
  have := w.isLt
  rw [show (256 : Nat) ^ 8 = 2 ^ 64 by decide, Nat.mod_eq_of_lt this, Nat.mod_eq_of_lt this]

theorem le64_eq (w : Word) : ∃ b0 b1 b2 b3 b4 b5 b6 b7, le64 w = [b0, b1, b2, b3, b4, b5, b6, b7] :=
  ⟨_, _, _, _, _, _, _, _, rfl⟩

theorem decRaw_le64 (xs : List Word) : decRaw (xs.flatMap le64) = some xs := by
  induction xs with
  | nil => rfl
  | cons w xs ih =>
    obtain ⟨b0, b1, b2, b3, b4, b5, b6, b7, h⟩ := le64_eq w
    have hw : leWord [b0, b1, b2, b3, b4, b5, b6, b7] = w := h ▸ leWord_le64 w
    simp only [List.flatMap_cons, h, List.cons_append, List.nil_append, decRaw, ih, Option.map_some, hw]

theorem flatMap_le64_length (xs : List Word) : (xs.flatMap le64).length = 8 * xs.length := by
  induction xs with
  | nil => rfl
  | cons w xs ih => simp [le64, leBytes_length, ih]; omega

theorem splitBy_spec {α : Type} (cs : List Nat) : ∀ l : List α, cs.sum = l.length →
    (splitBy cs l).map List.length = cs ∧ (splitBy cs l).flatten = l := by
  induction cs with
  | nil => intro l h; simp [splitBy]; exact (List.eq_nil_of_length_eq_zero h.symm)
  | cons c cs ih =>
    intro l h
    simp only [List.sum_cons] at h
    obtain ⟨h1, h2⟩ := ih (l.drop c) (by simp; omega)
    simp only [splitBy, List.map_cons, List.length_take, h1, List.flatten_cons, h2, List.take_append_drop]
    exact ⟨by rw [Nat.min_eq_left (by omega)], trivial⟩

theorem splitBy_length {α : Type} (cs : List Nat) (l : List α) : (splitBy cs l).length = cs.length := by
  induction cs generalizing l with
  | nil => rfl
  | cons c cs ih => simp [splitBy, ih]

/-- The partition sizes telescope: `partition_bounds` covers exactly the `n` values. -/
theorem partCounts_sum (n porder : Nat) : (partCounts n porder).sum = n := by
  have key : ∀ m, ((List.range m).map fun p => ((p + 1) * n) >>> porder - (p * n) >>> porder).sum =
      (m * n) >>> porder := by
    intro m
    induction m with
    | zero => simp
    | succ m ih =>
      rw [List.range_succ, List.map_append, List.sum_append, ih]
      simp only [List.map_cons, List.map_nil, List.sum_cons, List.sum_nil, Nat.add_zero,
        Nat.shiftRight_eq_div_pow]
      have : m * n / 2 ^ porder ≤ (m + 1) * n / 2 ^ porder :=
        Nat.div_le_div_right (Nat.mul_le_mul_right _ (Nat.le_succ m))
      omega
  unfold partCounts
  rw [key, Nat.shiftRight_eq_div_pow, Nat.mul_comm, Nat.mul_div_cancel _ (Nat.two_pow_pos porder)]

theorem partCounts_length (n porder : Nat) : (partCounts n porder).length = 2 ^ porder := by
  simp [partCounts]

theorem encodeResiduals_length (predict : List Word → Word) (xs : List Word) :
    ∀ h, (encodeResiduals predict h xs).length = xs.length := by
  induction xs with
  | nil => intro h; rfl
  | cons x xs ih => intro h; simp [encodeResiduals, ih]

theorem parts_spec (s : Stream) (xs : List Word) (hl : s.params.length = 2 ^ s.porder) :
    (s.parts xs).map (fun p => p.2.2.length) = partCounts xs.length s.porder ∧
      ((s.parts xs).map (fun p => p.2.2)).flatten = resid s.order xs := by
  have hsum : (partCounts xs.length s.porder).sum = (resid s.order xs).length := by
    rw [partCounts_sum]; simp [resid, encodeResiduals_length]
  obtain ⟨h1, h2⟩ := splitBy_spec _ _ hsum
  have hz : (s.params.zip (splitBy (partCounts xs.length s.porder) (resid s.order xs))).map Prod.snd =
      splitBy (partCounts xs.length s.porder) (resid s.order xs) := by
    apply List.map_snd_zip
    simp [hl, splitBy_length, partCounts_length]
  constructor
  · rw [← h1, ← hz]; simp [Stream.parts, List.map_map, Function.comp_def]
  · rw [← h2, ← hz]; simp [Stream.parts, List.map_map, Function.comp_def]

/-- **A stream of integers written by `encode_ints` decodes to the integers**, for every choice of predictor order,
partition order and partition parameters that `Stream.Ok` allows: the bit layer (`stream_roundtrip`) composed with
the fixed predictors (`residual_stream_roundtrip`). -/
theorem ints_roundtrip (s : Stream) (xs : List Word) (h : s.Ok xs) :
    decInts xs.length (encInts s xs) = some xs := by
  obtain ⟨ho, hp, hn, hl, hparts⟩ := h
  obtain ⟨hc, hf⟩ := parts_spec s xs hl
  have := stream_roundtrip xs.length s.order s.porder ho hp hn (s.parts xs) hc
    (fun p hp => (hparts p hp).1) (fun p hp => (hparts p hp).2)
  unfold decInts encInts
  rw [this, hf]
  simp only [resid, List.map_map, Function.comp_def, BitVec.ofNat_toNat, BitVec.setWidth_eq, List.map_id']
  rw [residual_stream_roundtrip]

/-! ## The chunk round trip -/

theorem putVarint_ne_nil (v : Nat) : putVarint v ≠ [] := by
  rw [putVarint]; split <;> simp

theorem corrections_restore (gv : Grid → Word → Word) (g : Grid) :
    ∀ xs ks : List Word, xs.length = ks.length →
      List.zipWith (fun k c => floatBitsFromOrdered (orderedBits (gv g k) + c)) ks (corrections gv g xs ks) = xs := by
  intro xs
  induction xs with
  | nil => intro ks _; simp [corrections]
  | cons x xs ih =>
    intro ks h
    cases ks with
    | nil => simp at h
    | cons k ks =>
      simp only [corrections, List.zipWith_cons_cons, correction_restores_bits] at *
      rw [ih ks (by simpa using h)]

theorem corrections_length (gv : Grid → Word → Word) (g : Grid) (xs ks : List Word) (h : ks.length = xs.length) :
    (corrections gv g xs ks).length = xs.length := by
  simp [corrections, h]

theorem decBody_raw (gv : Grid → Word → Word) (xs : List Word) (hn : 0 < xs.length ∧ xs.length ≤ 32768) :
    decBody gv (encBody gv xs .raw) = some xs := by
  simp only [encBody, List.cons_append, List.nil_append, decBody,
    getVarint_putVarint _ _ (show xs.length < 2 ^ 64 by omega)]
  have := flatMap_le64_length xs
  simp [decRaw_le64, this]
  exact ⟨fun h => by simp [h] at hn, hn.2⟩

theorem decBody_float (gv : Grid → Word → Word) (xs : List Word) (s : Stream)
    (hn : 0 < xs.length ∧ xs.length ≤ 32768) (h : s.Ok (xs.map orderedBits)) :
    decBody gv (encBody gv xs (.float s)) = some xs := by
  have hi := ints_roundtrip s _ h
  rw [List.length_map] at hi
  simp only [encBody, List.cons_append, List.nil_append, decBody,
    getVarint_putVarint _ _ (show xs.length < 2 ^ 64 by omega), hi]
  simp [List.map_map, Function.comp_def, orderedBits_left_inverse]
  exact ⟨fun h => by simp [h] at hn, hn.2⟩

theorem decGridTail_none (gv : Grid → Word → Word) (g : Grid) (n : Nat) (idx : List Nat) (ks : List Word)
    (hl : idx.length < 2 ^ 64) (hi : decInts n idx = some ks) :
    decGridTail gv g n (0 :: (putVarint idx.length ++ idx)) = some (ks.map (gv g)) := by
  simp [decGridTail, getVarint_putVarint _ _ hl, hi]

theorem decGridTail_some (gv : Grid → Word → Word) (g : Grid) (n : Nat) (idx fb : List Nat) (ks : List Word)
    (hl : idx.length < 2 ^ 64) (hi : decInts n idx = some ks) :
    decGridTail gv g n (1 :: (putVarint idx.length ++ (idx ++ fb))) =
      (decInts n fb).map fun cs => List.zipWith (fun k c => floatBitsFromOrdered (orderedBits (gv g k) + c)) ks cs := by
  simp [decGridTail, getVarint_putVarint _ _ hl, List.take_left', List.drop_left', hi]
  intro h; omega

theorem decGrid_header (gv : Grid → Word → Word) (shifted : Bool) (n mode : Nat) (scale offset : Word) (t : List Nat)
    (hm : mode ≤ 1) (hs : scaleOk scale = true) (ho : shifted = true → finite offset = true) :
    decGrid gv shifted n (mode :: (le64 scale ++ ((if shifted then le64 offset else []) ++ t))) =
      decGridTail gv (Enc.gridOf shifted mode scale offset) n t := by
  have hl8 : (le64 scale).length = 8 := leBytes_length _ _
  have hlo : (le64 offset).length = 8 := leBytes_length _ _
  cases shifted with
  | false =>
    simp [decGrid, Enc.gridOf, hl8, List.take_left', List.drop_left', leWord_le64, hm, hs]
    intro h; omega
  | true =>
    have h16 : (le64 scale ++ le64 offset).length = 16 := by simp [hl8, hlo]
    simp only [decGrid, if_true, List.length_append, hl8, hlo, Enc.gridOf]
    rw [List.take_left' hl8, List.drop_left' hl8, List.take_left' hlo, ← List.append_assoc,
      List.drop_left' h16, leWord_le64, leWord_le64]
    simp [hm, hs, ho rfl]
    intro h; omega

theorem decBody_grid (gv : Grid → Word → Word) (xs : List Word) (shifted : Bool) (mode : Nat) (scale offset : Word)
    (ks : List Word) (sk : Stream) (fix : Option Stream) (hn : 0 < xs.length ∧ xs.length ≤ 32768)
    (h : (Enc.grid shifted mode scale offset ks sk fix).Ok gv xs) :
    decBody gv (encBody gv xs (.grid shifted mode scale offset ks sk fix)) = some xs := by
  obtain ⟨hm, hs, ho, hk, hsk, hlen, hfix⟩ := h
  have hi := ints_roundtrip sk ks hsk
  rw [hk] at hi
  have hgrid : ∀ t, decGrid gv shifted xs.length (mode :: (le64 scale ++ ((if shifted then le64 offset else []) ++ t))) =
      decGridTail gv (Enc.gridOf shifted mode scale offset) xs.length t :=
    fun t => decGrid_header gv shifted xs.length mode scale offset t hm hs ho
  have hx : ¬ (xs.length = 0 ∨ 32768 < xs.length) := by omega
  have hv : ((if shifted = true then 3 else 2) = 2 ∨ (if shifted = true then 3 else 2) = 3) ∧
      ¬ ((if shifted = true then 3 else 2) = 2 ∧ (1 : Nat) = 0) ∧
      ¬ ((if shifted = true then 3 else 2) = 2 ∧ (1 : Nat) = 2) ∧
      ((if shifted = true then 3 else 2) = 3 ↔ shifted = true) := by
    cases shifted <;> simp
  have hd : decide ((if shifted = true then 3 else 2) = 3) = shifted := by cases shifted <;> rfl
  cases fix with
  | none =>
    simp only [encBody, List.cons_append, List.nil_append, List.append_assoc, decBody,
      getVarint_putVarint _ _ (show xs.length < 2 ^ 64 by omega), if_neg hx, if_neg hv.2.1, if_neg hv.2.2.1,
      and_true, if_pos hv.1, hd]
    rw [hgrid, decGridTail_none _ _ _ _ _ hlen hi]
    exact congrArg some hfix
  | some fs =>
    have hc := ints_roundtrip fs _ hfix
    rw [corrections_length gv _ xs ks hk] at hc
    simp only [encBody, List.cons_append, List.nil_append, List.append_assoc, decBody,
      getVarint_putVarint _ _ (show xs.length < 2 ^ 64 by omega), if_neg hx, if_neg hv.2.1, if_neg hv.2.2.1,
      and_true, if_pos hv.1, hd]
    rw [hgrid, decGridTail_some _ _ _ _ _ _ hlen hi, hc, Option.map_some]
    exact congrArg some (corrections_restore gv _ xs ks hk.symm)

theorem decBody_encBody (gv : Grid → Word → Word) (xs : List Word) (e : Enc)
    (hn : 0 < xs.length ∧ xs.length ≤ 32768) (h : e.Ok gv xs) : decBody gv (encBody gv xs e) = some xs := by
  cases e with
  | raw => exact decBody_raw gv xs hn
  | float s => exact decBody_float gv xs s hn h
  | grid shifted mode scale offset ks sk fix => exact decBody_grid gv xs shifted mode scale offset ks sk fix hn h

/-- Every body starts with version 2 or 3 and has at least 3 bytes (version, kind, a varint). -/
theorem encBody_head (gv : Grid → Word → Word) (xs : List Word) (e : Enc) :
    ∃ v rest, encBody gv xs e = v :: rest ∧ (v = 2 ∨ v = 3) ∧ 2 ≤ rest.length := by
  have hp := putVarint_ne_nil xs.length
  have : 1 ≤ (putVarint xs.length).length := List.length_pos_iff.mpr hp
  cases e with
  | raw => exact ⟨2, _, rfl, Or.inl rfl, by simp; omega⟩
  | float s => exact ⟨2, _, rfl, Or.inl rfl, by simp; omega⟩
  | grid shifted mode scale offset ks sk fix =>
    refine ⟨if shifted then 3 else 2, _, rfl, by cases shifted <;> simp, ?_⟩
    simp; omega

theorem verified_seal (crc : List Nat → Nat) (b : List Nat) (v : Nat) (rest : List Nat) (hb : b = v :: rest)
    (hv : v = 2 ∨ v = 3) (hl : 2 ≤ rest.length) : verified crc (b ++ le32 (crc b)) = some b := by
  have h4 : (le32 (crc b)).length = 4 := leBytes_length _ _
  have hlen : (b ++ le32 (crc b)).length - 4 = b.length := by simp [h4]
  subst hb
  simp only [verified, List.cons_append]
  rw [← List.cons_append, hlen, List.take_left' rfl, List.drop_left' rfl]
  have : ¬ (v :: rest ++ le32 (crc (v :: rest))).length < 7 := by
    rw [List.length_append, h4, List.length_cons]; omega
  simp only [this, if_false, if_true, show v = 2 ∨ v = 3 ∨ v = 5 ∨ v = 6 by omega, not_true_eq_false]

/-- **The Grizzbit 1 chunk round trip, on bytes.** For 1 to 32768 samples that `validate` accepts and every encoder
choice meeting `Enc.Ok` (raw; float bits with any valid stream; a version-2 or version-3 grid with mode 0 or 1, a
positive finite scale, a finite offset in version 3 and any indices, with or without corrections), decoding the
sealed bytes gives the samples back, bit for bit.
It holds for every checksum function and every grid-value function (the same on both sides). -/
theorem chunk_roundtrip (crc : List Nat → Nat) (gv : Grid → Word → Word) (xs : List Word) (e : Enc)
    (hn : 0 < xs.length ∧ xs.length ≤ 32768) (hv : ∀ x ∈ xs, valid x = true) (he : e.Ok gv xs) :
    decode crc gv (encode crc gv xs e) = some xs := by
  obtain ⟨v, rest, hb, hver, hl⟩ := encBody_head gv xs e
  unfold decode encode
  rw [verified_seal crc _ v rest hb hver hl]
  simp only [decBody_encBody gv xs e hn he, List.all_eq_true.mpr hv, if_true]

/-- **A checksum mismatch is rejected**: whatever the body, if the last 4 bytes are not the checksum of the others,
`decode` gives `none`. -/
theorem checksum_mismatch (crc : List Nat → Nat) (gv : Grid → Word → Word) (body tail : List Nat)
    (ht : tail.length = 4) (h : le32 (crc body) ≠ tail) : decode crc gv (body ++ tail) = none := by
  have hv : verified crc (body ++ tail) = none := by
    unfold verified
    split
    · rfl
    · have hlen : (body ++ tail).length - 4 = body.length := by simp [ht]
      rw [hlen, List.take_left' rfl, List.drop_left' rfl]
      simp [h]
  simp [decode, hv]

/-- **Every sample `decode` returns passes `validate`** (finite, within ±1e9), whatever the bytes. -/
theorem decode_valid (crc : List Nat → Nat) (gv : Grid → Word → Word) (e : List Nat) (xs : List Word)
    (h : decode crc gv e = some xs) : ∀ x ∈ xs, valid x = true := by
  unfold decode at h
  split at h
  · cases h
  · split at h
    · cases h
    · split at h
      · cases h; exact List.all_eq_true.mp ‹_›
      · cases h

/-- **Corruption that keeps the checksum is still caught where the format forbids it**: a version-2 chunk whose
kind is neither raw, grid nor float, or a version-3 chunk of any kind but grid, is rejected. -/
theorem decBody_bad_kind (gv : Grid → Word → Word) (v kind : Nat) (rest : List Nat)
    (hk : ¬ ((v = 2 ∧ (kind = 0 ∨ kind = 1 ∨ kind = 2)) ∨ (v = 3 ∧ kind = 1))) :
    decBody gv (v :: kind :: rest) = none := by
  simp only [decBody]
  split
  · rfl
  · split
    · rfl
    · rw [if_neg (by omega), if_neg (by omega), if_neg (by omega)]

end Morlet.Chunk
