import Morlet
import Lean

/-! Check transitive axiom dependencies of every theorem in the project namespace.
The six bv_decide declarations explicitly trust Lean's compiled LRAT checker. -/
open Lean in
run_cmd do
  let env ← getEnv
  let allowed := [`propext, `Quot.sound, `Classical.choice]
  let nativeChecks := [
    `Morlet.Codec.orderedBits_left_inverse._native.bv_decide.ax_1_5,
    `Morlet.Codec.orderedBits_right_inverse._native.bv_decide.ax_1_5,
    `Morlet.Codec.zigzag_left_inverse._native.bv_decide.ax_1_5,
    `Morlet.Codec.zigzag_right_inverse._native.bv_decide.ax_1_5,
    `Morlet.Codec.residual_inverse._native.bv_decide.ax_1_5,
    `Morlet.ChunkV6.f32_bits._native.bv_decide.ax_1_5]
  let expected := [
    `Morlet.Codec.orderedBits_left_inverse,
    `Morlet.Codec.orderedBits_right_inverse,
    `Morlet.Codec.zigzag_left_inverse,
    `Morlet.Codec.zigzag_right_inverse,
    `Morlet.Codec.residual_inverse,
    `Morlet.Codec.correction_restores_bits,
    `Morlet.Codec.signed_zeros_distinct,
    `Morlet.Codec.residual_stream_roundtrip,
    `Morlet.Codec.float_word_stream_roundtrip,
    `Morlet.Readback.raw_payload_roundtrip,
    `Morlet.Readback.chunk_roundtrip,
    `Morlet.Readback.bit_exact_range_readback,
    `Morlet.Readback.bit_exact_raw_range_readback,
    `Morlet.Envelope.dot_comm,
    `Morlet.Envelope.bestThrough_symmetric,
    `Morlet.Envelope.distance_symmetric,
    `Morlet.Envelope.bestThrough_step,
    `Morlet.Envelope.bestThrough_monotone,
    `Morlet.Envelope.lag_sum_le_best,
    `Morlet.Envelope.bestThrough_upper,
    `Morlet.Envelope.score_antitone,
    `Morlet.Envelope.distance_antitone,
    `Morlet.Envelope.rejected_has_better_witnesses,
    `Morlet.Envelope.top_kept,
    `Morlet.Envelope.threshold_tie_kept,
    `Morlet.Fft.interchange,
    `Morlet.Fft.butterfly_comm,
    `Morlet.Fft.blocks_disjoint,
    `Morlet.Fft.stage_eq,
    `Morlet.Fft.fft_eq,
    `Morlet.Fft.table_index_lt,
    `Morlet.Fft.table_step_mul,
    `Morlet.Fft.table_angle_eq,
    `Morlet.Fft.table_entry_eq,
    `Morlet.Binary64.rne_spec,
    `Morlet.Binary64.log2_mul_pow,
    `Morlet.Binary64.round_nat,
    `Morlet.Binary64.round_one_pow2,
    `Morlet.Binary64.ofNat_pow2,
    `Morlet.Binary64.mul_pow2,
    `Morlet.Binary64.div_pow2,
    `Morlet.Binary64.scalesExactly,
    `Morlet.Binary64.angle_ne_out,
    `Morlet.Binary64.twoPi_eq,
    `Morlet.Binary64.twoPi_angle_ne_out,
    `Morlet.Binary64.table_entry_eq_binary64,
    `Morlet.FftDft.fold_local,
    `Morlet.FftDft.stageNew_spec,
    `Morlet.FftDft.rev_rev,
    `Morlet.FftDft.stages_inv,
    `Morlet.FftDft.fftNew_is_dft,
    `Morlet.FftDft.fft_is_dft,
    `Morlet.FftDft.sum_roots_zero,
    `Morlet.FftDft.fft_inverse,
    `Morlet.FftError.stageG_spec,
    `Morlet.FftError.run_rel,
    `Morlet.FftError.bnd_add,
    `Morlet.FftError.round_pair,
    `Morlet.FftError.prod_err,
    `Morlet.FftError.local_step,
    `Morlet.FftError.run_error,
    `Morlet.FftError.fft_error,
    `Morlet.FftError.errB_le,
    `Morlet.FftError.fft_error_closed,
    `Morlet.FftError.exactBf_eq_bf,
    `Morlet.FftError.fft_error_dft,
    `Morlet.Bitstream.get_put,
    `Morlet.Bitstream.getUnary_unary,
    `Morlet.Bitstream.getRice_rice,
    `Morlet.Bitstream.decPart_encPart,
    `Morlet.Bitstream.width_ok,
    `Morlet.Bitstream.decParts_encParts,
    `Morlet.Bitstream.padding_ok,
    `Morlet.Bitstream.getVarint_putVarint,
    `Morlet.Bitstream.get_none,
    `Morlet.Bitstream.getUnary_zeros,
    `Morlet.Bitstream.getRice_truncated,
    `Morlet.Bitstream.decPart_truncated,
    `Morlet.Bitstream.getVarint_truncated,
    `Morlet.BitWriter.shl_or_eq,
    `Morlet.BitWriter.word_lt,
    `Morlet.BitWriter.pushBits_abs,
    `Morlet.BitWriter.put_bits,
    `Morlet.BitWriter.rice_noWrap,
    `Morlet.BitWriter.putRice_bits,
    `Morlet.BitWriter.finish_bits,
    `Morlet.BitWriter.ops_bytes,
    `Morlet.BitWriter.decStream_truncated,
    `Morlet.BitWriter.stream_roundtrip,
    `Morlet.Middle.even,
    `Morlet.Middle.odd,
    `Morlet.RiceLength.partition_length,
    `Morlet.RiceLength.three_candidates,
    `Morlet.Chunk.decRaw_le64,
    `Morlet.Chunk.partCounts_sum,
    `Morlet.Chunk.ints_roundtrip,
    `Morlet.Chunk.corrections_restore,
    `Morlet.Chunk.decBody_encBody,
    `Morlet.Chunk.verified_seal,
    `Morlet.Chunk.chunk_roundtrip,
    `Morlet.Chunk.checksum_mismatch,
    `Morlet.Chunk.decode_valid,
    `Morlet.Chunk.decBody_bad_kind,
    `Morlet.Lpc.lpc_roundtrip,
    `Morlet.Lpc.ints_roundtrip_lpc,
    `Morlet.ChunkV6.f32_bits,
    `Morlet.ChunkV6.fromOrd32_ord32,
    `Morlet.ChunkV6.corr6_corrections,
    `Morlet.ChunkV6.expand_runsFrom,
    `Morlet.ChunkV6.checkRuns_ofNat,
    `Morlet.ChunkV6.decBody6_encBody6,
    `Morlet.ChunkV6.chunk6_roundtrip,
    `Morlet.ChunkV6.checksum_mismatch6,
    `Morlet.ChunkV6.decode6_valid,
    `Morlet.ChunkV6.decBody6_bad_kind,
    `Morlet.ChunkV6.decSignMag_bad_sign,
    `Morlet.ChunkV6.checkRuns_sum,
    `Morlet.ChunkV6.corr6_out_of_range]
  for name in expected do
    match env.find? name with
    | some (.thmInfo _) => pure ()
    | _ => throwError "Missing expected theorem {name}"
  for name in nativeChecks do
    match env.find? name with
    | some (.axiomInfo _) => pure ()
    | _ => throwError "Missing expected native-check axiom {name}"
  let mut count : Nat := 0
  for (name, info) in env.constants.toList do
    if (`Morlet).isPrefixOf name then
      if let .thmInfo _ := info then
        let axioms ← collectAxioms name
        for ax in axioms do
          unless allowed.contains ax || nativeChecks.contains ax do
            throwError "Unapproved axiom {ax} in {name}"
        logInfo m!"{name}: {axioms}"
        count := count + 1
  logInfo m!"Audited {count} theorem declarations: no sorryAx or unapproved axioms."
