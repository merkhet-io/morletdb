import Morlet.Chunk

/-! # LPC streams (issue #751, steps 3 and 4)

The linear predictor of Grizzbit 2.1 (`crates/grizzbit/src/g21.rs`: `Lpc::write`, `Lpc::read`, `sign_extend`,
`Lpc::predict_at`), used by the streams of chunk versions 5 and 6: predictor field 7, then the order − 1 (5 bits), the
precision − 1 (4 bits, precision at most 15), the shift (5 bits) and the coefficients, `precision` bits each in two's
complement, the first multiplying `x[i−1]`; then the partitions as in every stream.

Prediction is the format's definition, `Lpc::predict_at`: below the order, the fixed order-2 predictor
(`min(2, i)`); from the order on, the wrapping sum of `c_j · x[i−j]`, shifted right arithmetically. Rust's unrolled
kernels (`restore_padded`) are tested against `predict_at`; their equality is not proved here.

The encoder's LPC search (autocorrelation, Levinson-Durbin, quantisation, order choice) is not modelled: the round
trip holds for every coefficient list, precision and shift the writer can write, provided each coefficient fits in
`precision` bits (`CoefOk`), which the quantisation guarantees. -/
namespace Morlet.Lpc
open Morlet.Bitstream Morlet.BitWriter Morlet.Codec Morlet.Chunk

/-- `sign_extend(v, bits)`: `((v << (64 - bits)) as i64) >> (64 - bits)`. -/
def signExt (p v : Nat) : Word := ((BitVec.ofNat 64 v) <<< (64 - p)).sshiftRight (64 - p)

/-- The wrapping dot product of the coefficients (newest first) with the history (newest first). -/
def dot : List Word → List Word → Word
  | c :: cs, x :: xs => c * x + dot cs xs
  | _, _ => 0

/-- `Lpc::predict_at` with newest-first history `h` (so `h.length` is `i`; `(h.take order).length < order` is
`i < order` without walking the whole history). -/
def lpcPredict (cs : List Word) (shift : Nat) (h : List Word) : Word :=
  if (h.take cs.length).length < cs.length then fixedPredict 2 h else (dot cs h).sshiftRight shift

/-- The LPC stream after its 3-bit predictor field: partition order, LPC header, coefficients, partitions, padding.
`none` for a precision above 15, a partition order above 8, `n >> porder = 0`, truncation or trailing bits. -/
def decLpcStream (n : Nat) (s : List Bool) : Option (List Word × Nat × List Nat) :=
  match get 4 s with
  | none => none
  | some (porder, s) =>
    if 8 < porder ∨ n >>> porder = 0 then none else
    match get 5 s with
    | none => none
    | some (o1, s) => match get 4 s with
      | none => none
      | some (p1, s) => match get 5 s with
        | none => none
        | some (shift, s) =>
          if 15 < p1 + 1 then none else
          match decFixed (p1 + 1) (o1 + 1) s with
          | none => none
          | some (vs, s) =>
            match decParts (partCounts n porder) s with
            | none => none
            | some (us, rest) =>
              if restIsPadding rest then some (vs.map (signExt (p1 + 1)), shift, us) else none

/-- `decode_stream(bytes, n, lpc)`: with `lpc` and predictor field 7, an LPC stream; otherwise the fixed-predictor
stream of `decInts` (which rejects fields 5 to 7). -/
def decIntsL (lpc : Bool) (n : Nat) (bytes : List Nat) : Option (List Word) :=
  match get 3 (bytesBits bytes) with
  | none => none
  | some (o, s) =>
    if o = 7 then
      if lpc then
        match decLpcStream n s with
        | none => none
        | some (cs, shift, us) => some (decodeResiduals (lpcPredict cs shift) [] (us.map (BitVec.ofNat 64)))
      else none
    else decInts n bytes

/-- An LPC stream's encoder choices. -/
structure LpcStream where
  porder : Nat
  cs : List Word
  prec : Nat
  shift : Nat
  params : List (Nat × Nat)

def lpcResid (s : LpcStream) (xs : List Word) : List Nat :=
  (encodeResiduals (lpcPredict s.cs s.shift) [] xs).map BitVec.toNat

def LpcStream.parts (s : LpcStream) (xs : List Word) : List (Nat × Nat × List Nat) :=
  (s.params.zip (splitBy (partCounts xs.length s.porder) (lpcResid s xs))).map fun p => (p.1.1, p.1.2, p.2)

/-- `write_lpc_stream` with `Lpc::write`: field 7, partition order, header, coefficients (`c as u64`, low `prec`
bits), partitions, `finish`. -/
def LpcStream.ops (s : LpcStream) (xs : List Word) : List Op :=
  .put 7 3 :: .put s.porder 4 :: .put (s.cs.length - 1) 5 :: .put (s.prec - 1) 4 :: .put s.shift 5 ::
    (s.cs.map fun c => .put c.toNat s.prec) ++ (s.parts xs).flatMap (fun p => partOps p.1 p.2.1 p.2.2)

def encLpc (s : LpcStream) (xs : List Word) : List Nat := finish (run empty (s.ops xs))

/-- A coefficient fits in `p` bits: reading back its low `p` bits and sign-extending gives it again. -/
def CoefOk (p : Nat) (c : Word) : Prop := signExt p (c.toNat % 2 ^ p) = c

def LpcStream.Ok (s : LpcStream) (xs : List Word) : Prop :=
  1 ≤ s.cs.length ∧ s.cs.length ≤ 32 ∧ 1 ≤ s.prec ∧ s.prec ≤ 15 ∧ s.shift ≤ 31 ∧ (∀ c ∈ s.cs, CoefOk s.prec c) ∧
    s.porder ≤ 8 ∧ 0 < xs.length >>> s.porder ∧ s.params.length = 2 ^ s.porder ∧
    ∀ p ∈ s.parts xs, PartOk p.1 p.2.1 p.2.2 ∧ (p.1 = 0 → 2 ^ 64 - 1 ∉ p.2.2)

theorem lpc_parts_spec (s : LpcStream) (xs : List Word) (hl : s.params.length = 2 ^ s.porder) :
    (s.parts xs).map (fun p => p.2.2.length) = partCounts xs.length s.porder ∧
      ((s.parts xs).map (fun p => p.2.2)).flatten = lpcResid s xs := by
  have hsum : (partCounts xs.length s.porder).sum = (lpcResid s xs).length := by
    rw [partCounts_sum]; simp [lpcResid, encodeResiduals_length]
  obtain ⟨h1, h2⟩ := splitBy_spec _ _ hsum
  have hz : (s.params.zip (splitBy (partCounts xs.length s.porder) (lpcResid s xs))).map Prod.snd =
      splitBy (partCounts xs.length s.porder) (lpcResid s xs) := by
    apply List.map_snd_zip
    simp [hl, splitBy_length, partCounts_length]
  constructor
  · rw [← h1, ← hz]; simp [LpcStream.parts, List.map_map, Function.comp_def]
  · rw [← h2, ← hz]; simp [LpcStream.parts, List.map_map, Function.comp_def]

theorem coef_bits (cs : List Word) (p : Nat) :
    (cs.map fun c => Op.put c.toNat p).flatMap Op.bits =
      (cs.map fun c => c.toNat % 2 ^ p).flatMap (fun v => bitsOf v p) := by
  induction cs with
  | nil => rfl
  | cons c cs ih =>
    simp only [List.map_cons, List.flatMap_cons, Op.bits, ih, bitsOf_mod c.toNat p p (Nat.le_refl p)]

/-- The partition operations are calls Rust can make, for partitions meeting `PartOk` without the `put_rice` wrap. -/
theorem partsOps_ok (ps : List (Nat × Nat × List Nat))
    (h : ∀ p ∈ ps, PartOk p.1 p.2.1 p.2.2 ∧ (p.1 = 0 → 2 ^ 64 - 1 ∉ p.2.2)) :
    ∀ o ∈ ps.flatMap (fun p => partOps p.1 p.2.1 p.2.2), o.ok := by
  intro o hoM
  simp only [List.mem_flatMap] at hoM
  obtain ⟨p, hpM, hop⟩ := hoM
  obtain ⟨⟨hk, hv, hesc⟩, hz⟩ := h p hpM
  have hk64 : p.1 < 2 ^ 64 := Nat.lt_of_le_of_lt hk (by decide)
  unfold partOps at hop
  simp only [List.mem_cons] at hop
  rcases hop with rfl | hop
  · exact ⟨hk64, by decide⟩
  · by_cases he : p.1 = ESCAPE
    · obtain ⟨hw, _⟩ := hesc he
      simp only [he, if_true, List.mem_cons, List.mem_map] at hop
      rcases hop with rfl | ⟨v, hvM, rfl⟩
      · exact ⟨Nat.lt_of_le_of_lt hw (by decide), by decide⟩
      · exact ⟨hv v hvM, hw⟩
    · simp only [he, if_false, List.mem_map] at hop
      obtain ⟨v, hvM, rfl⟩ := hop
      unfold ESCAPE at hk he
      exact ⟨hv v hvM, by omega,
        rice_noWrap v p.1 (hv v hvM) (by omega) fun h0 heq => hz h0 (heq ▸ hvM)⟩

/-- **An LPC stream decodes to the values written**, for every coefficient list, precision, shift and partitioning
`LpcStream.Ok` allows: the bit layer composed with the LPC predictor (`residual_stream_roundtrip`). -/
theorem lpc_roundtrip (s : LpcStream) (xs : List Word) (h : s.Ok xs) :
    decIntsL true xs.length (encLpc s xs) = some xs := by
  obtain ⟨ho1, ho2, hp1, hp2, hsh, hc, hpo, hn, hl, hparts⟩ := h
  obtain ⟨hcnt, hf⟩ := lpc_parts_spec s xs hl
  have hok : ∀ o ∈ s.ops xs, o.ok := by
    intro o hoM
    simp only [LpcStream.ops, List.mem_cons, List.mem_append, List.mem_map] at hoM
    rcases hoM with (rfl | rfl | rfl | rfl | rfl | ⟨c, _, rfl⟩) | hoM
    · exact ⟨by decide, by decide⟩
    · exact ⟨by omega, by decide⟩
    · exact ⟨by omega, by decide⟩
    · exact ⟨by omega, by decide⟩
    · exact ⟨by omega, by decide⟩
    · exact ⟨c.isLt, by omega⟩
    · exact partsOps_ok _ hparts o hoM
  obtain ⟨pad, hbytes, hpad, _⟩ := ops_bytes _ hok
  have hcv : ∀ v ∈ s.cs.map (fun c => c.toNat % 2 ^ s.prec), v < 2 ^ s.prec := by
    intro v hv; simp only [List.mem_map] at hv; obtain ⟨c, _, rfl⟩ := hv; exact Nat.mod_lt _ (Nat.two_pow_pos _)
  have hcs : (s.cs.map (fun c => c.toNat % 2 ^ s.prec)).map (signExt s.prec) = s.cs := by
    rw [List.map_map]
    conv => rhs; rw [← List.map_id s.cs]
    exact List.map_congr_left (fun c hcM => hc c hcM)
  have hlen : (s.cs.map (fun c => c.toNat % 2 ^ s.prec)).length = s.cs.length - 1 + 1 := by
    simp; omega
  have hpre : s.prec - 1 + 1 = s.prec := by omega
  unfold decIntsL encLpc
  rw [hbytes]
  simp only [LpcStream.ops, List.flatMap_cons, List.flatMap_append, Op.bits, coef_bits, partsOps_bits,
    List.append_assoc, get_put]
  simp only [if_true]
  unfold decLpcStream
  simp only [get_put, Nat.mod_eq_of_lt (show s.porder < 2 ^ 4 by omega),
    Nat.mod_eq_of_lt (show s.cs.length - 1 < 2 ^ 5 by omega), Nat.mod_eq_of_lt (show s.prec - 1 < 2 ^ 4 by omega),
    Nat.mod_eq_of_lt (show s.shift < 2 ^ 5 by omega), hpre]
  rw [if_neg (by omega), if_neg (by omega), ← hlen, decFixed_enc _ _ _ hcv, ← hcnt]
  simp only [decParts_encParts _ _ (fun p hp => (hparts p hp).1)]
  have hpadOk : restIsPadding (List.replicate pad false) = true := by simp [restIsPadding]; omega
  simp only [hpadOk, if_true, hcs, hf, lpcResid, List.map_map, Function.comp_def, BitVec.ofNat_toNat,
    BitVec.setWidth_eq, List.map_id']
  rw [residual_stream_roundtrip]

/-- A fixed-predictor stream read with LPC allowed decodes as before: its predictor field (0 to 4) is not 7. -/
theorem ints_roundtrip_lpc (lpc : Bool) (s : Stream) (xs : List Word) (h : s.Ok xs) :
    decIntsL lpc xs.length (encInts s xs) = some xs := by
  have hr := ints_roundtrip s xs h
  obtain ⟨ho, hp, _, _, hparts⟩ := h
  have hok : ∀ o ∈ (Op.put s.order 3 :: Op.put s.porder 4 :: (s.parts xs).flatMap
      (fun p => partOps p.1 p.2.1 p.2.2)), o.ok := by
    intro o hoM
    simp only [List.mem_cons] at hoM
    rcases hoM with rfl | rfl | hoM
    · exact ⟨by omega, by decide⟩
    · exact ⟨by omega, by decide⟩
    · exact partsOps_ok _ hparts o hoM
  obtain ⟨pad, hbytes, _, _⟩ := ops_bytes _ hok
  unfold decIntsL
  rw [show encInts s xs = finish (run empty (Op.put s.order 3 :: Op.put s.porder 4 :: (s.parts xs).flatMap
      (fun p => partOps p.1 p.2.1 p.2.2))) from rfl, hbytes]
  simp only [List.flatMap_cons, Op.bits, List.append_assoc, get_put,
    Nat.mod_eq_of_lt (show s.order < 2 ^ 3 by omega), if_neg (show s.order ≠ 7 by omega)]
  exact hr

end Morlet.Lpc
