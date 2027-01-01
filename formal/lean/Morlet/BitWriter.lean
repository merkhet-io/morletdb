import Morlet.Bitstream

/-! # Rust's accumulator bit writer (issue #751, step 1)

`BitWriter` in `crates/grizzbit/src/lib.rs` keeps fewer than 32 pending bits in a 64-bit accumulator `acc`, emits a
big-endian 32-bit word whenever 32 or more are pending, and pads the last byte with zeros in `finish`. Its comment
claims the bytes are "the MSB-first bit sequence of the calls". This file proves that claim for the model below.

**The model.** The state is the bytes emitted, `acc` and the pending count `bits`. Rust's `u64` operations are
written in `Nat`, and the lemmas `shl_or_eq` and `word_lt` show the two agree on the values the writer reaches:
`(acc << n) | v` does not overflow and equals `acc·2^n + v` (`acc < 2^bits`, `bits < 32`, `n ≤ 32`, `v < 2^n`);
`(acc >> bits) as u32` is `acc / 2^bits`, already below `2^32`; `acc & ((1 << bits) - 1)` is `acc % 2^bits`;
`x as u8` is `x % 256`.

**Results.** `put_bits` (`put`), `putRice_bits` (`put_rice`, both the one-word fast path and the unary path) and
`finish_bits`; `ops_bytes` composes them: the bytes of a writer that performs a list of `put`/`put_rice` calls and
then `finish` are the concatenated bit sequences of `Morlet/Bitstream.lean`, padded with zeros to a whole byte.
`stream_roundtrip` then reads a whole entropy-coded stream (header with Rust's limits, the partitions
`partition_bounds` prescribes, padding) back from those bytes. -/

namespace Morlet.BitWriter
open Morlet.Bitstream

/-! ## Bit lemmas -/

theorem bitsOf_mod (x k : Nat) : ∀ j, j ≤ k → bitsOf (x % 2 ^ k) j = bitsOf x j := by
  intro j
  induction j with
  | zero => intro _; rfl
  | succ j ih =>
    intro hj
    simp only [bitsOf, ih (by omega), Nat.testBit_mod_two_pow]
    simp; omega

/-- The top `m` bits of an `m + n`-bit field, then its low `n` bits. -/
theorem bitsOf_add (x m n : Nat) : bitsOf x (m + n) = bitsOf (x / 2 ^ n) m ++ bitsOf x n := by
  induction m with
  | zero => simp [bitsOf]
  | succ m ih =>
    rw [show m + 1 + n = (m + n) + 1 by omega]
    simp only [bitsOf, ih, List.cons_append]
    congr 1
    rw [← Nat.shiftRight_eq_div_pow, Nat.testBit_shiftRight, Nat.add_comm]

/-- `a·2^n + v` in `m + n` bits is `a` in `m` bits followed by `v` in `n` bits (`v < 2^n`). -/
theorem bitsOf_split (a v m n : Nat) (hv : v < 2 ^ n) :
    bitsOf (a * 2 ^ n + v) (m + n) = bitsOf a m ++ bitsOf v n := by
  rw [bitsOf_add]
  have h1 : (a * 2 ^ n + v) / 2 ^ n = a := by
    rw [Nat.add_comm (a * 2 ^ n) v, Nat.add_mul_div_right _ _ (Nat.two_pow_pos n), Nat.div_eq_of_lt hv,
      Nat.zero_add]
  have h2 : bitsOf (a * 2 ^ n + v) n = bitsOf v n := by
    rw [← bitsOf_mod (a * 2 ^ n + v) n n (Nat.le_refl n), Nat.add_comm (a * 2 ^ n) v,
      Nat.add_mul_mod_self_right, Nat.mod_eq_of_lt hv]
  rw [h1, h2]

theorem bitsOf_zero (n : Nat) : bitsOf 0 n = List.replicate n false := by
  induction n with
  | zero => rfl
  | succ n ih => simp [bitsOf, ih, List.replicate_succ]

theorem bitsOf_one (q : Nat) : bitsOf 1 (q + 1) = List.replicate q false ++ [true] := by
  have := bitsOf_split 0 1 q 1 (by decide)
  simp only [Nat.zero_mul, Nat.zero_add] at this
  rw [this, bitsOf_zero]; rfl

/-! ## The writer -/

structure W where
  out : List Nat
  acc : Nat
  bits : Nat

/-- The bits of a byte list, each byte most significant bit first. -/
def bytesBits (bs : List Nat) : List Bool := bs.flatMap (fun b => bitsOf b 8)

/-- What a writer state stands for: the bits emitted, then the pending bits. -/
def abs (w : W) : List Bool := bytesBits w.out ++ bitsOf w.acc w.bits

def Inv (w : W) : Prop := w.bits < 32 ∧ w.acc < 2 ^ w.bits ∧ ∀ b ∈ w.out, b < 256

/-- `word.to_be_bytes()` for a 32-bit word. -/
def beBytes (word : Nat) : List Nat := [word / 2 ^ 24 % 256, word / 2 ^ 16 % 256, word / 2 ^ 8 % 256, word % 256]

/-- `push_bits(v, n)` (`v < 2^n`, `n ≤ 32`): shift `v` in; once 32 or more bits are pending, emit the top 32 as a
big-endian word and keep the rest. -/
def pushBits (w : W) (v n : Nat) : W :=
  if 32 ≤ w.bits + n then
    { out := w.out ++ beBytes ((w.acc * 2 ^ n + v) / 2 ^ (w.bits + n - 32)),
      acc := (w.acc * 2 ^ n + v) % 2 ^ (w.bits + n - 32),
      bits := w.bits + n - 32 }
  else { out := w.out, acc := w.acc * 2 ^ n + v, bits := w.bits + n }

/-- The `u64` expression `(acc << n) | v` does not overflow and equals `acc·2^n + v`. -/
theorem shl_or_eq (acc bits v n : Nat) (hb : bits < 32) (ha : acc < 2 ^ bits) (hn : n ≤ 32) (hv : v < 2 ^ n) :
    acc <<< n ||| v = acc * 2 ^ n + v ∧ acc * 2 ^ n + v < 2 ^ 64 := by
  refine ⟨?_, ?_⟩
  · rw [← Nat.shiftLeft_add_eq_or_of_lt hv, Nat.shiftLeft_eq]
  · have h1 : acc * 2 ^ n + v < 2 ^ bits * 2 ^ n := by
      have := Nat.mul_le_mul_right (2 ^ n) (show acc + 1 ≤ 2 ^ bits by omega)
      rw [Nat.succ_mul] at this; omega
    have h2 : 2 ^ bits * 2 ^ n ≤ 2 ^ 64 := by
      rw [← Nat.pow_add]; exact Nat.pow_le_pow_right (by decide) (by omega)
    omega

/-- The emitted word is below `2^32`, so `as u32` does not truncate. -/
theorem word_lt (acc bits v n : Nat) (ha : acc < 2 ^ bits) (hv : v < 2 ^ n) (h32 : 32 ≤ bits + n) :
    (acc * 2 ^ n + v) / 2 ^ (bits + n - 32) < 2 ^ 32 := by
  have h1 : acc * 2 ^ n + v < 2 ^ (bits + n) := by
    have := Nat.mul_le_mul_right (2 ^ n) (show acc + 1 ≤ 2 ^ bits by omega)
    rw [Nat.succ_mul, ← Nat.pow_add] at this; omega
  rw [Nat.div_lt_iff_lt_mul (Nat.two_pow_pos _), ← Nat.pow_add]
  have : 32 + (bits + n - 32) = bits + n := by omega
  rw [this]; exact h1

/-- The four big-endian bytes of a word are its low 32 bits. -/
theorem beBytes_bits (word : Nat) : bytesBits (beBytes word) = bitsOf word 32 := by
  have b8 : ∀ x, bitsOf (x % 256) 8 = bitsOf x 8 := fun x => bitsOf_mod x 8 8 (Nat.le_refl 8)
  have d : ∀ k, word / 2 ^ k / 2 ^ 8 = word / 2 ^ (k + 8) := fun k => by
    rw [Nat.div_div_eq_div_mul, ← Nat.pow_add]
  rw [show (32 : Nat) = 24 + 8 from rfl, bitsOf_add, show (24 : Nat) = 16 + 8 from rfl, bitsOf_add,
    show (16 : Nat) = 8 + 8 from rfl, bitsOf_add, d, d]
  simp only [bytesBits, beBytes, List.flatMap_cons, List.flatMap_nil, List.append_nil, List.append_assoc, b8]

theorem bytesBits_append (xs ys : List Nat) : bytesBits (xs ++ ys) = bytesBits xs ++ bytesBits ys := by
  simp [bytesBits]

/-- **`push_bits` appends `v` in `n` bits** and keeps the invariant. -/
theorem pushBits_abs (w : W) (v n : Nat) (hw : Inv w) (hv : v < 2 ^ n) (hn : n ≤ 32) :
    abs (pushBits w v n) = abs w ++ bitsOf v n ∧ Inv (pushBits w v n) := by
  obtain ⟨hb, ha, ho⟩ := hw
  have hsplit := bitsOf_split w.acc v w.bits n hv
  unfold pushBits
  by_cases h32 : 32 ≤ w.bits + n
  · rw [if_pos h32]
    have hword := word_lt w.acc w.bits v n ha hv h32
    generalize hA : w.acc * 2 ^ n + v = A at hsplit hword
    generalize hr : w.bits + n - 32 = r at hword
    have hrn : w.bits + n = 32 + r := by omega
    have hA' : bitsOf A (32 + r) = bitsOf (A / 2 ^ r) 32 ++ bitsOf (A % 2 ^ r) r := by
      have := bitsOf_split (A / 2 ^ r) (A % 2 ^ r) 32 r (Nat.mod_lt _ (Nat.two_pow_pos r))
      rw [Nat.mul_comm, Nat.div_add_mod] at this; exact this
    refine ⟨?_, show r < 32 by omega, Nat.mod_lt _ (Nat.two_pow_pos r), ?_⟩
    · simp only [abs, bytesBits_append, beBytes_bits, List.append_assoc]
      rw [← hA', ← hrn, hsplit]
    · intro b hb'
      rcases List.mem_append.mp hb' with h | h
      · exact ho b h
      · simp only [beBytes, List.mem_cons, List.mem_nil_iff, or_false] at h
        rcases h with rfl | rfl | rfl | rfl <;> exact Nat.mod_lt _ (by decide)
  · rw [if_neg h32]
    refine ⟨?_, by simp only; omega, ?_, ho⟩
    · simp only [abs, List.append_assoc]; rw [hsplit]
    · simp only
      have := Nat.mul_le_mul_right (2 ^ n) (show w.acc + 1 ≤ 2 ^ w.bits by omega)
      rw [Nat.succ_mul, ← Nat.pow_add] at this; omega

/-- `put(v, n)` for `n ≤ 64`: above 32 bits, the high `n - 32` bits then the low 32; otherwise the masked value. -/
def put (w : W) (v n : Nat) : W :=
  if 32 < n then pushBits (pushBits w (v / 2 ^ 32 % 2 ^ (n - 32)) (n - 32)) (v % 2 ^ 32) 32
  else pushBits w (v % 2 ^ n) n

/-- **`put` appends the low `n` bits of `v`.** -/
theorem put_bits (w : W) (v n : Nat) (hw : Inv w) (hn : n ≤ 64) :
    abs (put w v n) = abs w ++ bitsOf v n ∧ Inv (put w v n) := by
  unfold put
  by_cases h : 32 < n
  · rw [if_pos h]
    have p1 := pushBits_abs w (v / 2 ^ 32 % 2 ^ (n - 32)) (n - 32) hw (Nat.mod_lt _ (Nat.two_pow_pos _)) (show n - 32 ≤ 32 by omega)
    have p2 := pushBits_abs _ (v % 2 ^ 32) 32 p1.2 (Nat.mod_lt v (Nat.two_pow_pos 32)) (Nat.le_refl 32)
    refine ⟨?_, p2.2⟩
    rw [p2.1, p1.1, List.append_assoc, ← bitsOf_split _ _ _ _ (Nat.mod_lt v (Nat.two_pow_pos 32))]
    have e : n - 32 + 32 = n := by omega
    rw [e, ← bitsOf_mod v n n (Nat.le_refl n)]
    congr 2
    -- `v % 2^n = (v / 2^32 % 2^(n-32))·2^32 + v % 2^32`
    have hn' : 2 ^ n = 2 ^ 32 * 2 ^ (n - 32) := by rw [← Nat.pow_add]; congr 1; omega
    rw [hn', Nat.mod_mul]; ac_rfl
  · rw [if_neg h]
    have p := pushBits_abs w _ _ hw (Nat.mod_lt v (Nat.two_pow_pos n)) (by omega)
    exact ⟨by rw [p.1, bitsOf_mod v n n (Nat.le_refl n)], p.2⟩

/-- `put_unary(q)`: 32 zero bits at a time, then `q` zeros and a one in one call. -/
def putUnary (w : W) (q : Nat) : W :=
  if 32 ≤ q then putUnary (put w 0 32) (q - 32) else put w 1 (q + 1)
termination_by q
decreasing_by omega

theorem putUnary_bits (q : Nat) : ∀ w : W, Inv w →
    abs (putUnary w q) = abs w ++ (List.replicate q false ++ [true]) ∧ Inv (putUnary w q) := by
  induction q using Nat.strongRecOn with
  | ind q ih =>
    intro w hw
    rw [putUnary]
    by_cases h : 32 ≤ q
    · rw [if_pos h]
      have p := put_bits w 0 32 hw (by decide)
      have r := ih (q - 32) (by omega) _ p.2
      refine ⟨?_, r.2⟩
      have e : List.replicate q false = List.replicate 32 false ++ List.replicate (q - 32) false := by
        rw [List.replicate_append_replicate]; congr 1; omega
      rw [r.1, p.1, bitsOf_zero, e]; simp only [List.append_assoc]
    · rw [if_neg h]
      have p := put_bits w 1 (q + 1) hw (by omega)
      exact ⟨by rw [p.1, bitsOf_one], p.2⟩

/-- `put_rice(v, k)`: in one `push_bits` when `q + 1 + k ≤ 32` (`q = v >> k`), else `put_unary(q)` and `put(v, k)`. -/
def putRice (w : W) (v k : Nat) : W :=
  if (v >>> k) + 1 + k ≤ 32 then pushBits w (2 ^ k + v % 2 ^ k) ((v >>> k) + 1 + k)
  else put (putUnary w (v >>> k)) v k

/-- Rust computes the fast-path test `q + 1 + k <= 32` in `u64`. It wraps only for `v = u64::MAX` with `k = 0`
(`rice_noWrap`), which `write_partitions` never writes: a partition holding that value has `sum ≥ 2^64 - 1`, so the
parameter search starts at `k ≥ 63 - bitlen(count)`, and chunks have far fewer than 2^62 values. The Nat model
agrees with Rust exactly when the test does not wrap. -/
def RiceNoWrap (v k : Nat) : Prop := (v >>> k) + 1 + k < 2 ^ 64

theorem rice_noWrap (v k : Nat) (hv : v < 2 ^ 64) (hk : k ≤ 62) (h : k = 0 → v ≠ 2 ^ 64 - 1) : RiceNoWrap v k := by
  unfold RiceNoWrap
  rw [Nat.shiftRight_eq_div_pow]
  by_cases h0 : k = 0
  · subst h0; have := h rfl; simp; omega
  · have : v / 2 ^ k ≤ v / 2 := Nat.div_le_div_left (Nat.le_trans (by decide) (Nat.pow_le_pow_right (by decide)
      (show 1 ≤ k by omega))) (by decide)
    omega

/-- **`put_rice` appends the Rice code of `v`**, on both paths, within Rust's domain: `v` is a `u64`, `k < 64` (Rust
evaluates `v >> k` first, and `u64` shifts agree with `Nat` shifts only below 64), and the `u64` fast-path test does
not wrap. -/
theorem putRice_bits (w : W) (v k : Nat) (hw : Inv w) (_hv : v < 2 ^ 64) (hk : k < 64) (_hq : RiceNoWrap v k) :
    abs (putRice w v k) = abs w ++ rice v k ∧ Inv (putRice w v k) := by
  unfold putRice rice
  by_cases h : (v >>> k) + 1 + k ≤ 32
  · rw [if_pos h]
    have hlow := Nat.mod_lt v (Nat.two_pow_pos k)
    have hval : 2 ^ k + v % 2 ^ k < 2 ^ ((v >>> k) + 1 + k) := by
      rw [Nat.pow_add, Nat.pow_succ]
      have : 1 ≤ 2 ^ (v >>> k) := Nat.one_le_two_pow
      have := Nat.mul_le_mul_right (2 ^ k) (Nat.mul_le_mul_right 2 this)
      omega
    have p := pushBits_abs w _ _ hw hval h
    refine ⟨?_, p.2⟩
    rw [p.1]
    have e := bitsOf_split 1 (v % 2 ^ k) ((v >>> k) + 1) k hlow
    rw [Nat.one_mul] at e
    rw [e, bitsOf_one, bitsOf_mod v k k (Nat.le_refl k)]
    simp
  · rw [if_neg h]
    have u := putUnary_bits (v >>> k) w hw
    have p := put_bits _ v k u.2 (by omega)
    refine ⟨?_, p.2⟩
    rw [p.1, u.1]; simp

/-- `finish`: whole pending bytes, then the last partial byte shifted up (padded with zeros); `as u8` keeps the low
8 bits. -/
def finishBytes (acc : Nat) : Nat → List Nat
  | bits => if 8 ≤ bits then acc / 2 ^ (bits - 8) % 256 :: finishBytes acc (bits - 8)
    else if 0 < bits then [acc * 2 ^ (8 - bits) % 256] else []
termination_by bits => bits
decreasing_by omega

def finish (w : W) : List Nat := w.out ++ finishBytes w.acc w.bits

theorem finishBytes_bits (acc : Nat) : ∀ bits, bytesBits (finishBytes acc bits) =
    bitsOf acc bits ++ List.replicate ((8 - bits % 8) % 8) false := by
  intro bits
  induction bits using Nat.strongRecOn with
  | ind bits ih =>
    rw [finishBytes]
    by_cases h8 : 8 ≤ bits
    · rw [if_pos h8]
      simp only [bytesBits, List.flatMap_cons]
      have r := ih (bits - 8) (by omega)
      simp only [bytesBits] at r
      rw [r, bitsOf_mod _ 8 8 (Nat.le_refl 8)]
      have e : bits = 8 + (bits - 8) := by omega
      have hs := bitsOf_split (acc / 2 ^ (bits - 8)) (acc % 2 ^ (bits - 8)) 8 (bits - 8)
        (Nat.mod_lt _ (Nat.two_pow_pos _))
      rw [Nat.mul_comm, Nat.div_add_mod, ← e] at hs
      rw [← bitsOf_mod acc (bits - 8) (bits - 8) (Nat.le_refl _), ← List.append_assoc, ← hs]
      congr 2; omega
    · rw [if_neg h8]
      by_cases h0 : 0 < bits
      · rw [if_pos h0]
        simp only [bytesBits, List.flatMap_cons, List.flatMap_nil, List.append_nil]
        rw [bitsOf_mod _ 8 8 (Nat.le_refl 8)]
        have hm : bits % 8 = bits := Nat.mod_eq_of_lt (by omega)
        rw [hm, Nat.mod_eq_of_lt (show 8 - bits < 8 by omega)]
        have hs := bitsOf_split acc 0 bits (8 - bits) (Nat.two_pow_pos _)
        rw [Nat.add_zero, show bits + (8 - bits) = 8 by omega, bitsOf_zero] at hs
        exact hs
      · rw [if_neg h0]
        have : bits = 0 := by omega
        subst this; rfl

/-- **`finish` emits the bits, padded with zeros to a whole byte.** -/
theorem finish_bits (w : W) : bytesBits (finish w) = abs w ++ List.replicate ((8 - w.bits % 8) % 8) false := by
  simp [finish, abs, bytesBits_append, finishBytes_bits]

/-! ## A sequence of calls -/

/-- The calls `write_partitions` and the header make. -/
inductive Op where
  | put (v n : Nat)
  | rice (v k : Nat)

def Op.bits : Op → List Bool
  | .put v n => bitsOf v n
  | .rice v k => Bitstream.rice v k

/-- The calls Rust can make: `u64` values, `put` widths up to 64, Rice parameters below 64, and no wrap in
`put_rice`'s test. -/
def Op.ok : Op → Prop
  | .put v n => v < 2 ^ 64 ∧ n ≤ 64
  | .rice v k => v < 2 ^ 64 ∧ k < 64 ∧ RiceNoWrap v k

def step (w : W) : Op → W
  | .put v n => put w v n
  | .rice v k => putRice w v k

def run (w : W) (ops : List Op) : W := ops.foldl step w

theorem run_bits (ops : List Op) : ∀ w : W, Inv w → (∀ o ∈ ops, o.ok) →
    abs (run w ops) = abs w ++ ops.flatMap Op.bits ∧ Inv (run w ops) := by
  induction ops with
  | nil => intro w hw _; simp [run, hw]
  | cons o ops ih =>
    intro w hw hok
    have ho := hok o List.mem_cons_self
    have hs : abs (step w o) = abs w ++ o.bits ∧ Inv (step w o) := by
      cases o with
      | put v n => exact put_bits w v n hw ho.2
      | rice v k => exact putRice_bits w v k hw ho.1 ho.2.1 ho.2.2
    have r := ih (step w o) hs.2 (fun o' h => hok o' (List.mem_cons_of_mem _ h))
    refine ⟨?_, r.2⟩
    simp only [run, List.foldl_cons] at r ⊢
    rw [r.1, hs.1]; simp

def empty : W := ⟨[], 0, 0⟩

theorem bytesBits_length (l : List Nat) : (bytesBits l).length = 8 * l.length := by
  induction l with
  | nil => rfl
  | cons b l ih => simp only [bytesBits] at ih ⊢; simp [List.flatMap_cons, ih]; omega

/-- **The bytes of a fresh writer after a list of calls and `finish`** are the calls' bit sequences, padded with
fewer than 8 zero bits to a whole byte. -/
theorem ops_bytes (ops : List Op) (hok : ∀ o ∈ ops, o.ok) :
    ∃ pad, bytesBits (finish (run empty ops)) = ops.flatMap Op.bits ++ List.replicate pad false ∧ pad < 8 ∧
      ((ops.flatMap Op.bits).length + pad) % 8 = 0 := by
  have r := run_bits ops empty ⟨by decide, by decide, by simp [empty]⟩ hok
  have he : abs empty = [] := rfl
  rw [he, List.nil_append] at r
  refine ⟨(8 - (run empty ops).bits % 8) % 8, ?_, by omega, ?_⟩
  · rw [finish_bits, r.1]
  · have hl := congrArg List.length r.1
    simp only [abs, List.length_append, bitsOf_length, bytesBits_length] at hl
    rw [← hl]; omega

/-! ## A whole entropy-coded stream -/

/-- The calls for one partition, as `write_partitions` makes them. -/
def partOps (k width : Nat) (vs : List Nat) : List Op :=
  .put k 6 :: if k = ESCAPE then .put width 7 :: vs.map (fun v => .put v width) else vs.map (fun v => .rice v k)

theorem partOps_bits (k width : Nat) (vs : List Nat) : (partOps k width vs).flatMap Op.bits = encPart k width vs := by
  unfold partOps encPart
  by_cases h : k = ESCAPE
  · simp [h, Op.bits, List.flatMap_map]
  · simp [h, Op.bits, List.flatMap_map]

theorem partsOps_bits (ps : List (Nat × Nat × List Nat)) :
    (ps.flatMap (fun p => partOps p.1 p.2.1 p.2.2)).flatMap Op.bits = encParts ps := by
  induction ps with
  | nil => rfl
  | cons p ps ih => simp only [List.flatMap_cons, List.flatMap_append, encParts]; rw [partOps_bits, ih]

/-- A stream of `n` values as `decode_stream` reads it without LPC (`decode_ints`, versions 2 and 3), before
prediction: the 3-bit predictor order and 4-bit partition order, rejected when the order exceeds `MAX_ORDER = 4`,
the partition order exceeds `MAX_PARTITION_ORDER = 8` or `n >> porder` is 0 ("predictor header"); then the
`2^porder` partitions with the sizes `partition_bounds` gives; then only padding (`rest_is_padding`, else "trailing
data"). -/
def decStream (n : Nat) (s : List Bool) : Option (Nat × Nat × List Nat) :=
  match get 3 s with
  | none => none
  | some (order, t) => match get 4 t with
    | none => none
    | some (porder, u) =>
      if 4 < order ∨ 8 < porder ∨ n >>> porder = 0 then none
      else match decParts (partCounts n porder) u with
        | none => none
        | some (vs, rest) => if restIsPadding rest then some (order, porder, vs) else none

/-- A stream cut inside its 7-bit header is rejected. -/
theorem decStream_truncated (n : Nat) (s : List Bool) (h : s.length < 7) : decStream n s = none := by
  unfold decStream
  by_cases h3 : 3 ≤ s.length
  · have e : Bitstream.get 3 s = some (valOf (s.take 3), s.drop 3) := by simp [Bitstream.get, h3]
    rw [e]; dsimp only
    rw [get_none 4 (s.drop 3) (by simp; omega)]
  · rw [get_none 3 s (by omega)]

/-- **Round trip through bytes.** A stream of `n` values written by Rust's writer — a header Rust's decoder accepts,
the partitions `partition_bounds` prescribes for `n` and `porder` (`hc`), each meeting `PartOk`, then `finish` —
reads back, from the bytes it produced, as the header and the concatenated partition values. `hz` excludes the one
input on which Rust's `put_rice` test wraps (`RiceNoWrap`), which the encoder never produces. -/
theorem stream_roundtrip (n order porder : Nat) (ho : order ≤ 4) (hp : porder ≤ 8) (hn : 0 < n >>> porder)
    (ps : List (Nat × Nat × List Nat)) (hc : ps.map (fun p => p.2.2.length) = partCounts n porder)
    (h : ∀ p ∈ ps, PartOk p.1 p.2.1 p.2.2) (hz : ∀ p ∈ ps, p.1 = 0 → 2 ^ 64 - 1 ∉ p.2.2) :
    decStream n
      (bytesBits (finish (run empty (.put order 3 :: .put porder 4 ::
        ps.flatMap (fun p => partOps p.1 p.2.1 p.2.2))))) =
      some (order, porder, (ps.map (fun p => p.2.2)).flatten) := by
  have hok : ∀ o ∈ (Op.put order 3 :: Op.put porder 4 :: ps.flatMap (fun p => partOps p.1 p.2.1 p.2.2)), o.ok := by
    intro o hoM
    simp only [List.mem_cons, List.mem_flatMap] at hoM
    rcases hoM with rfl | rfl | ⟨p, hpM, hop⟩
    · exact ⟨Nat.lt_of_le_of_lt ho (by decide), by decide⟩
    · exact ⟨Nat.lt_of_le_of_lt hp (by decide), by decide⟩
    · obtain ⟨hk, hv, hesc⟩ := h p hpM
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
            rice_noWrap v p.1 (hv v hvM) (by omega) fun h0 heq => hz p hpM h0 (heq ▸ hvM)⟩
  obtain ⟨pad, hbytes, hpad, _⟩ := ops_bytes _ hok
  rw [hbytes]
  simp only [List.flatMap_cons, Op.bits, partsOps_bits, List.append_assoc]
  simp only [decStream, get_put, Nat.mod_eq_of_lt (show order < 2 ^ 3 by omega),
    Nat.mod_eq_of_lt (show porder < 2 ^ 4 by omega)]
  rw [if_neg (by intro h'; rcases h' with h' | h' | h' <;> omega), ← hc, decParts_encParts ps _ h]
  have : restIsPadding (List.replicate pad false) = true := by simp [restIsPadding]; omega
  simp [this]

end Morlet.BitWriter
