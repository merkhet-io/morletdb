import Std

/-! # Grizzbit's bit layer (issue #751, step 1)

`crates/grizzbit/src/lib.rs` writes every integer stream as an MSB-first bit sequence: `BitWriter::put` (the low
`n` bits of a value), `put_rice` (a Rice code: `v >> k` zero bits, a one bit, the low `k` bits), partitions with a
6-bit Rice parameter or the escape `63` (a 7-bit width, then fixed-width values), and zero padding to a whole byte.
`BitReader` reads them back (`get`, `get_unary`, `get_rice`) and rejects truncation, oversized quotients, escape
widths above 64 and trailing data.

This file proves, on bit sequences (`List Bool`, most significant bit first):
- each reader inverts its writer and leaves the rest of the stream untouched (`get_put`, `getUnary_unary`,
  `getRice_rice`);
- a partition, and a list of partitions, decode to the values written (`decPart_encPart`, `decParts_encParts`),
  for the escape width the encoder chooses (`width_ok`);
- padding to a whole byte is accepted (`padding_ok`);
- varints round-trip for every `u64` (`getVarint_putVarint`);
- truncated input is rejected: a field with too few bits (`get_none`), a unary or Rice code without its one bit or
  remainder (`getUnary_zeros`, `getRice_truncated`), a partition without its parameter (`decPart_truncated`), a
  varint without its last byte (`getVarint_truncated`); `decStream_truncated` in `BitWriter.lean` covers the header.

The reader functions return `none` where Rust returns a `CodecError`; they are total, as Rust's are. The bit-level
model is stated in `Nat`: every value is below `2^64`, which the theorems assume where Rust's `u64` needs it.
`Morlet/BitWriter.lean` proves that Rust's accumulator writer produces exactly these bit sequences as bytes. -/

namespace Morlet.Bitstream

/-! ## Bits of a value -/

/-- The low `n` bits of `v`, most significant first (`BitWriter::put(v, n)`). -/
def bitsOf (v : Nat) : Nat → List Bool
  | 0 => []
  | n + 1 => v.testBit n :: bitsOf v n

/-- The value of a bit list read most significant first, on top of `acc`. -/
def valAcc (acc : Nat) : List Bool → Nat
  | [] => acc
  | b :: bs => valAcc (2 * acc + b.toNat) bs

def valOf (bs : List Bool) : Nat := valAcc 0 bs

@[simp] theorem bitsOf_length (v n : Nat) : (bitsOf v n).length = n := by
  induction n with
  | zero => rfl
  | succ n ih => simp [bitsOf, ih]

theorem testBit_toNat (v n : Nat) : (v.testBit n).toNat = v / 2 ^ n % 2 := by
  rw [Nat.testBit_eq_decide_div_mod_eq]
  rcases Nat.mod_two_eq_zero_or_one (v / 2 ^ n) with h | h <;> simp [h]

theorem valAcc_bitsOf (acc v n : Nat) : valAcc acc (bitsOf v n) = acc * 2 ^ n + v % 2 ^ n := by
  induction n generalizing acc with
  | zero => simp [bitsOf, valAcc, Nat.mod_one]
  | succ n ih =>
    simp only [bitsOf, valAcc, ih, testBit_toNat]
    rw [Nat.mod_pow_succ, Nat.pow_succ]
    grind

theorem valOf_bitsOf (v n : Nat) : valOf (bitsOf v n) = v % 2 ^ n := by
  simp [valOf, valAcc_bitsOf]

theorem valAcc_append (acc : Nat) (xs ys : List Bool) : valAcc acc (xs ++ ys) = valAcc (valAcc acc xs) ys := by
  induction xs generalizing acc with
  | nil => rfl
  | cons b bs ih => simp [valAcc, ih]

/-! ## Reading bits -/

/-- `BitReader::get(n)`: `n` bits as a value, or `none` if fewer remain ("truncated bitstream"). -/
def get (n : Nat) (s : List Bool) : Option (Nat × List Bool) :=
  if n ≤ s.length then some (valOf (s.take n), s.drop n) else none

theorem get_put (v n : Nat) (s : List Bool) : get n (bitsOf v n ++ s) = some (v % 2 ^ n, s) := by
  have h1 : (bitsOf v n ++ s).take n = bitsOf v n := by simp
  have h2 : (bitsOf v n ++ s).drop n = s := by simp
  simp [get, h1, h2, valOf_bitsOf]

theorem get_none (n : Nat) (s : List Bool) (h : s.length < n) : get n s = none := by
  unfold get; rw [if_neg (by omega)]

/-- `BitReader::get_unary`: the number of zero bits before the first one bit, or `none` if there is none. -/
def getUnary : List Bool → Option (Nat × List Bool)
  | [] => none
  | true :: s => some (0, s)
  | false :: s => (getUnary s).map (fun p => (p.1 + 1, p.2))

theorem getUnary_unary (q : Nat) (s : List Bool) : getUnary (List.replicate q false ++ true :: s) = some (q, s) := by
  induction q with
  | zero => rfl
  | succ q ih => simp [List.replicate_succ, getUnary, ih]

/-! ## Rice codes -/

/-- `BitWriter::put_rice(v, k)`: `v >> k` zero bits, a one bit, then the low `k` bits of `v`. -/
def rice (v k : Nat) : List Bool := List.replicate (v >>> k) false ++ true :: bitsOf v k

/-- `BitReader::get_rice(k)`: a unary quotient `q`, rejected above `u64::MAX >> k` ("rice quotient"), then `k` bits;
the value is `(q << k) | r`. -/
def getRice (k : Nat) (s : List Bool) : Option (Nat × List Bool) :=
  match getUnary s with
  | none => none
  | some (q, t) =>
    if (2 ^ 64 - 1) >>> k < q then none
    else match get k t with
      | none => none
      | some (r, u) => some (q <<< k ||| r, u)

theorem shiftLeft_or_mod (v k : Nat) : v >>> k <<< k ||| v % 2 ^ k = v := by
  apply Nat.eq_of_testBit_eq
  intro i
  simp only [Nat.testBit_or, Nat.testBit_shiftLeft, Nat.testBit_shiftRight, Nat.testBit_mod_two_pow]
  by_cases h : i < k
  · simp [h]; intro h'; omega
  · have : k + (i - k) = i := by omega
    simp [h, this]; omega

/-- Within Rust's domain: `v` is a `u64` and `k < 64`, where `u64` shifts agree with `Nat` shifts. -/
theorem getRice_rice (v k : Nat) (s : List Bool) (hv : v < 2 ^ 64) (_hk : k < 64) :
    getRice k (rice v k ++ s) = some (v, s) := by
  have hq : ¬ (2 ^ 64 - 1) >>> k < v >>> k := by
    simp only [Nat.shiftRight_eq_div_pow]
    exact Nat.not_lt.mpr (Nat.div_le_div_right (by omega))
  simp only [getRice, rice, List.append_assoc, List.cons_append, getUnary_unary, if_neg hq, get_put,
    shiftLeft_or_mod]

/-! ## Partitions -/

/-- The Rice parameter value that marks an escaped partition. -/
def ESCAPE : Nat := 63

/-- One partition as `write_partitions` writes it: the 6-bit parameter `k`, then for the escape a 7-bit width and
each value in that many bits, otherwise each value as a Rice code. -/
def encPart (k width : Nat) (vs : List Nat) : List Bool :=
  bitsOf k 6 ++
    if k = ESCAPE then bitsOf width 7 ++ vs.flatMap (fun v => bitsOf v width)
    else vs.flatMap (fun v => rice v k)

/-- `c` values of `width` bits each. -/
def decFixed (width : Nat) : Nat → List Bool → Option (List Nat × List Bool)
  | 0, s => some ([], s)
  | c + 1, s => match get width s with
    | none => none
    | some (v, t) => (decFixed width c t).map (fun p => (v :: p.1, p.2))

/-- `c` Rice codes with parameter `k`. -/
def decRice (k : Nat) : Nat → List Bool → Option (List Nat × List Bool)
  | 0, s => some ([], s)
  | c + 1, s => match getRice k s with
    | none => none
    | some (v, t) => (decRice k c t).map (fun p => (v :: p.1, p.2))

/-- One partition of `c` values as `decode_stream` reads it; an escape width above 64 is rejected
("escape width"). -/
def decPart (c : Nat) (s : List Bool) : Option (List Nat × List Bool) :=
  match get 6 s with
  | none => none
  | some (k, t) =>
    if k = ESCAPE then
      match get 7 t with
      | none => none
      | some (w, u) => if 64 < w then none else decFixed w c u
    else decRice k c t

theorem decFixed_enc (width : Nat) (vs : List Nat) (s : List Bool) (hv : ∀ v ∈ vs, v < 2 ^ width) :
    decFixed width vs.length (vs.flatMap (fun v => bitsOf v width) ++ s) = some (vs, s) := by
  induction vs with
  | nil => rfl
  | cons v vs ih =>
    have hv0 := hv v List.mem_cons_self
    simp only [List.length_cons, List.flatMap_cons, List.append_assoc, decFixed, get_put,
      Nat.mod_eq_of_lt hv0]
    rw [ih (fun w hw => hv w (List.mem_cons_of_mem _ hw))]; rfl

theorem decRice_enc (k : Nat) (vs : List Nat) (s : List Bool) (hv : ∀ v ∈ vs, v < 2 ^ 64) (hk : k < 64) :
    decRice k vs.length (vs.flatMap (fun v => rice v k) ++ s) = some (vs, s) := by
  induction vs with
  | nil => rfl
  | cons v vs ih =>
    simp only [List.length_cons, List.flatMap_cons, List.append_assoc, decRice,
      getRice_rice v k _ (hv v List.mem_cons_self) hk]
    rw [ih (fun w hw => hv w (List.mem_cons_of_mem _ hw))]; rfl

/-- The conditions `write_partitions` meets: `k` fits in 6 bits; an escaped partition has a width of at most 64
that holds every value; every value is a `u64`. -/
def PartOk (k width : Nat) (vs : List Nat) : Prop :=
  k ≤ ESCAPE ∧ (∀ v ∈ vs, v < 2 ^ 64) ∧ (k = ESCAPE → width ≤ 64 ∧ ∀ v ∈ vs, v < 2 ^ width)

/-- **A partition decodes to the values written**, and the rest of the stream is untouched. -/
theorem decPart_encPart (k width : Nat) (vs : List Nat) (s : List Bool) (h : PartOk k width vs) :
    decPart vs.length (encPart k width vs ++ s) = some (vs, s) := by
  obtain ⟨hk, hv, hesc⟩ := h
  have hk6 : k % 2 ^ 6 = k := Nat.mod_eq_of_lt (by unfold ESCAPE at hk; omega)
  by_cases he : k = ESCAPE
  · obtain ⟨hw, hvw⟩ := hesc he
    have hw7 : width % 2 ^ 7 = width := Nat.mod_eq_of_lt (by omega)
    simp only [decPart, encPart, if_pos he, List.append_assoc, get_put, hk6, hw7, if_neg (show ¬ 64 < width by omega)]
    exact decFixed_enc width vs s hvw
  · simp only [decPart, encPart, if_neg he, List.append_assoc, get_put, hk6]
    exact decRice_enc k vs s hv (by unfold ESCAPE at hk he; omega)

/-- The escape width the encoder chooses, `64 - max.leading_zeros()`: the bit length of the largest value. -/
def width (m : Nat) : Nat := if m = 0 then 0 else m.log2 + 1

/-- That width holds every value up to the maximum and is at most 64 for a `u64` maximum. -/
theorem width_ok (m : Nat) (hm : m < 2 ^ 64) : width m ≤ 64 ∧ ∀ v, v ≤ m → v < 2 ^ width m := by
  unfold width
  by_cases h0 : m = 0
  · subst h0; simp
  · simp only [if_neg h0]
    have hlog : m.log2 < 64 := (Nat.log2_lt h0).mpr hm
    refine ⟨by omega, fun v hv => ?_⟩
    have := Nat.lt_log2_self (n := m)
    exact Nat.lt_of_le_of_lt hv this

/-! ## All partitions, header and padding -/

/-- Partitions written one after another. -/
def encParts : List (Nat × Nat × List Nat) → List Bool
  | [] => []
  | (k, w, vs) :: ps => encPart k w vs ++ encParts ps

/-- Partitions of the given sizes read one after another; the values are concatenated, as `decode_stream` does. -/
def decParts : List Nat → List Bool → Option (List Nat × List Bool)
  | [], s => some ([], s)
  | c :: cs, s => match decPart c s with
    | none => none
    | some (vs, t) => (decParts cs t).map (fun p => (vs ++ p.1, p.2))

theorem decParts_encParts (ps : List (Nat × Nat × List Nat)) (s : List Bool)
    (h : ∀ p ∈ ps, PartOk p.1 p.2.1 p.2.2) :
    decParts (ps.map (fun p => p.2.2.length)) (encParts ps ++ s) =
      some ((ps.map (fun p => p.2.2)).flatten, s) := by
  induction ps with
  | nil => rfl
  | cons p ps ih =>
    obtain ⟨k, w, vs⟩ := p
    simp only [List.map_cons, encParts, List.append_assoc, decParts,
      decPart_encPart k w vs _ (h _ List.mem_cons_self)]
    rw [ih (fun q hq => h q (List.mem_cons_of_mem _ hq))]; rfl

/-- `partition_bounds(n, porder, p)` for every partition `p`: the sizes of the `2^porder` partitions of `n` values,
`((p + 1)·n >> porder) - (p·n >> porder)`. -/
def partCounts (n porder : Nat) : List Nat :=
  (List.range (2 ^ porder)).map fun p => ((p + 1) * n) >>> porder - (p * n) >>> porder

/-- `BitReader::rest_is_padding`: fewer than 8 bits remain and all are zero. -/
def restIsPadding (s : List Bool) : Bool := s.length < 8 && s.all (· == false)

/-- `BitWriter::finish` pads with zero bits to a whole byte; the reader accepts exactly that. -/
theorem padding_ok (bs : List Bool) :
    restIsPadding (List.replicate ((8 - bs.length % 8) % 8) false) = true := by
  simp [restIsPadding]; omega

/-! ## Varints (`put_varint`, `get_varint`)

Byte-level lengths and counts in the chunk headers. Bytes are numbers below 256. -/

/-- `put_varint`: seven bits per byte, low group first, the high bit set on every byte but the last. -/
def putVarint (v : Nat) : List Nat :=
  if v < 128 then [v] else (v % 128 + 128) :: putVarint (v / 128)
termination_by v
decreasing_by omega

/-- `get_varint`'s loop from bit position `shift` with the value `acc` read so far: `v |= ((b & 0x7f) as u64) <<
shift` (the `u64` shift drops bits at or above 2^64), stop at a byte below `0x80`; `none` when the bytes end
("truncated") or no byte ends the varint by `shift = 63` ("varint"). -/
def getVarintAux (shift acc : Nat) (bs : List Nat) : Option (Nat × List Nat) :=
  if 64 ≤ shift then none
  else match bs with
    | [] => none
    | b :: rest =>
      let v := acc ||| ((b % 128) <<< shift) % 2 ^ 64
      if b < 128 then some (v, rest) else getVarintAux (shift + 7) v rest
termination_by 64 - shift
decreasing_by omega

def getVarint (bs : List Nat) : Option (Nat × List Nat) := getVarintAux 0 0 bs

theorem putVarint_bytes (v : Nat) : ∀ b ∈ putVarint v, b < 256 := by
  induction v using Nat.strongRecOn with
  | ind v ih =>
    intro b hb
    rw [putVarint] at hb
    by_cases h : v < 128
    · simp only [if_pos h, List.mem_singleton] at hb; omega
    · simp only [if_neg h, List.mem_cons] at hb
      rcases hb with rfl | hb
      · omega
      · exact ih (v / 128) (by omega) b hb

theorem getVarintAux_put (v : Nat) : ∀ shift acc (s : List Nat), shift < 64 → acc < 2 ^ shift →
    v * 2 ^ shift < 2 ^ 64 → getVarintAux shift acc (putVarint v ++ s) = some (acc + v * 2 ^ shift, s) := by
  induction v using Nat.strongRecOn with
  | ind v ih =>
    intro shift acc s hsh hacc hv
    have hlow : (v % 128) * 2 ^ shift < 2 ^ 64 :=
      Nat.lt_of_le_of_lt (Nat.mul_le_mul_right _ (Nat.mod_le v 128)) hv
    have hor : acc ||| ((v % 128) <<< shift) % 2 ^ 64 = acc + (v % 128) * 2 ^ shift := by
      rw [Nat.shiftLeft_eq, Nat.mod_eq_of_lt hlow, Nat.or_comm, ← Nat.shiftLeft_eq,
        ← Nat.shiftLeft_add_eq_or_of_lt hacc, Nat.shiftLeft_eq, Nat.add_comm]
    rw [putVarint, getVarintAux.eq_def, if_neg (by omega)]
    by_cases h : v < 128
    · simp only [if_pos h, List.cons_append]
      rw [hor, Nat.mod_eq_of_lt h, List.nil_append]
    · simp only [if_neg h, List.cons_append]
      rw [if_neg (by omega)]
      have h64 : shift + 7 < 64 := by
        have h7 : 2 ^ 7 * 2 ^ shift ≤ v * 2 ^ shift := Nat.mul_le_mul_right _ (by omega)
        rw [← Nat.pow_add] at h7
        have : 7 + shift < 64 := (Nat.pow_lt_pow_iff_right (by decide)).mp (Nat.lt_of_le_of_lt h7 hv)
        omega
      have hb : (v % 128 + 128) % 128 = v % 128 := by omega
      rw [hb, hor]
      have hacc' : acc + v % 128 * 2 ^ shift < 2 ^ (shift + 7) := by
        rw [Nat.pow_add]
        have := Nat.mul_le_mul_right (2 ^ shift) (show v % 128 + 1 ≤ 2 ^ 7 by omega)
        rw [Nat.add_mul] at this; rw [Nat.mul_comm (2 ^ shift)]; omega
      have hv' : v / 128 * 2 ^ (shift + 7) < 2 ^ 64 := by
        rw [Nat.pow_add, Nat.mul_comm (2 ^ shift), ← Nat.mul_assoc]
        exact Nat.lt_of_le_of_lt (Nat.mul_le_mul_right _ (Nat.div_mul_le_self v 128)) hv
      rw [ih (v / 128) (by omega) (shift + 7) _ s h64 hacc' hv']
      congr 2
      have := Nat.div_add_mod v 128
      rw [Nat.pow_add]
      conv => rhs; rw [← this]
      grind

/-- **Varint round trip** for every `u64`, with the rest of the input untouched. -/
theorem getVarint_putVarint (v : Nat) (s : List Nat) (hv : v < 2 ^ 64) :
    getVarint (putVarint v ++ s) = some (v, s) := by
  have := getVarintAux_put v 0 0 s (by decide) (by decide) (by simpa using hv)
  simpa [getVarint] using this

/-! ## Truncated input is rejected

Rust returns `CodecError::Corrupt` ("truncated bitstream", "truncated", "varint"); the models return `none`. -/

theorem getUnary_zeros (q : Nat) : getUnary (List.replicate q false) = none := by
  induction q with
  | zero => rfl
  | succ q ih => simp [List.replicate_succ, getUnary, ih]

/-- A Rice code is rejected when its unary part has no terminating one bit, or when fewer than `k` remainder bits
follow it. -/
theorem getRice_truncated (k q : Nat) (t : List Bool) (ht : t.length < k) :
    getRice k (List.replicate q false) = none ∧ getRice k (List.replicate q false ++ true :: t) = none := by
  refine ⟨by simp only [getRice, getUnary_zeros], ?_⟩
  simp only [getRice, getUnary_unary]
  split
  · rfl
  · rw [get_none k t ht]

/-- A partition is rejected when its 6-bit parameter is cut off. -/
theorem decPart_truncated (c : Nat) (s : List Bool) (h : s.length < 6) : decPart c s = none := by
  simp only [decPart, get_none 6 s h]

theorem getVarintAux_cont (bs : List Nat) (h : ∀ b ∈ bs, 128 ≤ b) : ∀ shift acc, getVarintAux shift acc bs = none := by
  induction bs with
  | nil => intro shift acc; rw [getVarintAux.eq_def]; split <;> rfl
  | cons b bs ih =>
    intro shift acc
    rw [getVarintAux.eq_def]
    by_cases hs : 64 ≤ shift
    · rw [if_pos hs]
    · rw [if_neg hs]
      dsimp only
      rw [if_neg (show ¬ b < 128 by have := h b List.mem_cons_self; omega)]
      exact ih (fun x hx => h x (List.mem_cons_of_mem _ hx)) _ _

/-- A varint is rejected when no byte ends it: the empty input, and any run of continuation bytes (`≥ 0x80`), in
particular a varint cut before its last byte. -/
theorem getVarint_truncated (bs : List Nat) (h : ∀ b ∈ bs, 128 ≤ b) : getVarint bs = none :=
  getVarintAux_cont bs h 0 0

end Morlet.Bitstream
