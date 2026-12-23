import Morlet.Codec

/-! Bit-exact read-back for contiguous chunks, expressed over the stored sample words. -/
namespace Morlet.Readback
open Morlet.Codec

abbrev Byte := BitVec 8

/-- The little-endian layout shared by Grizzbit's raw payload and the raw interval result. -/
def littleEndian (word : Word) : List Byte :=
  [word.extractLsb' 0 8, word.extractLsb' 8 8, word.extractLsb' 16 8, word.extractLsb' 24 8,
   word.extractLsb' 32 8, word.extractLsb' 40 8, word.extractLsb' 48 8, word.extractLsb' 56 8]

def decodeRawPayload : List Byte → Option (List Word)
  | [] => some []
  | b0 :: b1 :: b2 :: b3 :: b4 :: b5 :: b6 :: b7 :: rest =>
    let word : Word := ((((((b7 ++ b6) ++ b5) ++ b4) ++ b3) ++ b2) ++ b1) ++ b0
    (decodeRawPayload rest).map (word :: ·)
  | _ => none

theorem raw_payload_roundtrip (samples : List Word) :
    decodeRawPayload (samples.flatMap littleEndian) = some samples := by
  induction samples with
  | nil => rfl
  | cons word rest ih =>
    simp only [List.flatMap_cons, littleEndian, List.cons_append, List.nil_append,
      decodeRawPayload, ih, Option.map_some]
    simp (disch := decide) only [BitVec.extractLsb'_append_extractLsb'_eq_extractLsb',
      BitVec.extractLsb'_eq_self]

abbrev Predictor := List Word → Word

/-- Grid entries pair the chosen index with the original sample word. Predictors and the
reconstructed grid can vary between chunks, and the two grid streams can use different predictors. -/
inductive Chunk
  | raw (samples : List Word)
  | float (predict : Predictor) (samples : List Word)
  | grid (gridValue : Word → Word) (predictIndices predictCorrections : Predictor)
      (entries : List (Word × Word))

def Chunk.original : Chunk → List Word
  | .raw samples | .float _ samples => samples
  | .grid _ _ _ entries => entries.map Prod.snd

/-- Raw payload bytes and compressed streams before Rice/varint packing. Functions stand for
the predictors and grid reconstructed from codec metadata. -/
inductive Payload
  | raw (bytes : List Byte)
  | float (predict : Predictor) (residuals : List Word)
  | grid (gridValue : Word → Word) (predictIndices predictCorrections : Predictor)
      (indices corrections : List Word)

def encodeChunk : Chunk → Payload
  | .raw samples => .raw (samples.flatMap littleEndian)
  | .float predict samples => .float predict (encodeResiduals predict [] (samples.map orderedBits))
  | .grid gridValue predictIndices predictCorrections entries =>
    let indices := entries.map Prod.fst
    let corrections := entries.map fun (index, sample) =>
      orderedBits sample - orderedBits (gridValue index)
    .grid gridValue predictIndices predictCorrections (encodeResiduals predictIndices [] indices)
      (encodeResiduals predictCorrections [] corrections)

def decodeChunk : Payload → Option (List Word)
  | .raw bytes => decodeRawPayload bytes
  | .float predict residuals =>
    some ((decodeResiduals predict [] residuals).map floatBitsFromOrdered)
  | .grid gridValue predictIndices predictCorrections indices corrections =>
    some (List.zipWith (fun index correction =>
      floatBitsFromOrdered (orderedBits (gridValue index) + correction))
      (decodeResiduals predictIndices [] indices) (decodeResiduals predictCorrections [] corrections))

theorem chunk_roundtrip (chunk : Chunk) :
    decodeChunk (encodeChunk chunk) = some chunk.original := by
  cases chunk with
  | raw samples => exact raw_payload_roundtrip samples
  | float predict samples =>
    exact congrArg some (float_word_stream_roundtrip predict samples)
  | grid gridValue predictIndices predictCorrections entries =>
    simp only [encodeChunk, decodeChunk, residual_stream_roundtrip, Chunk.original]
    induction entries with
    | nil => rfl
    | cons entry rest ih =>
      simp only [List.map_cons, List.zipWith_cons_cons, correction_restores_bits]
      rw [Option.some.inj ih]

/-- Clip at each chunk's endpoints and concatenate in start order, as in `for_interval_slices`.
The interval is relative to the first chunk. On recursion, the next chunk starts at zero. -/
private def readChunks {α : Type} : List (List α) → Nat → Nat → List α
  | [], _, _ => []
  | chunk :: rest, start, stop =>
    (chunk.drop start).take (min stop chunk.length - start) ++
      readChunks rest (start - chunk.length) (stop - chunk.length)

private theorem readChunks_eq_slice {α : Type} (chunks : List (List α)) (start stop : Nat) :
    readChunks chunks start stop = (chunks.flatten.drop start).take (stop - start) := by
  induction chunks generalizing start stop with
  | nil => simp [readChunks]
  | cons chunk rest ih =>
    simp only [readChunks, ih, List.flatten_cons, List.drop_append, List.take_append,
      List.length_drop]
    by_cases h : start ≤ chunk.length
    · have hStart : start - chunk.length = 0 := by omega
      have hFirst : min stop chunk.length - start = min (stop - start) (chunk.length - start) := by
        omega
      have hRest : stop - start - (chunk.length - start) = stop - chunk.length := by omega
      rw [hStart, hRest, hFirst, ← List.take_take]
      rw [List.take_of_length_le (show (chunk.drop start).length ≤ chunk.length - start by simp),
        Nat.sub_zero]
    · have hEmpty : chunk.drop start = [] := List.drop_of_length_le (by omega)
      have hRest : stop - start - (chunk.length - start) =
          stop - chunk.length - (start - chunk.length) := by omega
      simp only [hRest, hEmpty, List.take_nil, List.nil_append]

def readEncoded (payloads : List Payload) (start stop : Nat) : Option (List Word) := do
  let chunks ← payloads.mapM decodeChunk
  pure (readChunks chunks start stop)

/-- For every valid half-open interval, including reads spanning arbitrarily many chunks,
encoding and reading the interval returns the original IEEE-754 words in order. The model
also matches the clipped slice for out-of-range ends, so no interval bound is needed here. -/
theorem bit_exact_range_readback (chunks : List Chunk) (start stop : Nat) :
    readEncoded (chunks.map encodeChunk) start stop =
      some (((chunks.map Chunk.original).flatten.drop start).take (stop - start)) := by
  have decoded : (chunks.map encodeChunk).mapM decodeChunk =
      some (chunks.map Chunk.original) := by
    induction chunks with
    | nil => rfl
    | cons chunk rest ih =>
      simp [chunk_roundtrip, ih]
  unfold readEncoded
  rw [decoded]
  exact congrArg some (readChunks_eq_slice _ start stop)

/-- The byte result of the modeled raw read uses the original words' little-endian bytes. -/
theorem bit_exact_raw_range_readback (chunks : List Chunk) (start stop : Nat) :
    (readEncoded (chunks.map encodeChunk) start stop).map (·.flatMap littleEndian) =
      some ((((chunks.map Chunk.original).flatten.drop start).take (stop - start)).flatMap
        littleEndian) := by
  rw [bit_exact_range_readback, Option.map_some]

end Morlet.Readback
