import Morlet.BitWriter

/-! # The bit-layer models against Rust's Grizzbit, byte for byte (issue #751)

A test, not a proof. `testdata/bitstream-model/v1.txt` records, from `crates/grizzbit/src/lib.rs`:
- writer cases: a list of `put(v, n)` / `put_rice(v, k)` calls and the bytes `BitWriter` produced after `finish`;
- stream cases: integer inputs, the bytes `encode_ints` produced, and the zigzagged residuals of the predictor it
  chose;
- varints: values and the bytes `put_varint` produced.

The Rust test `bit_layer_matches_the_lean_model_fixture` fails unless the current code reproduces the file. This file
fails unless the writer model of `Morlet/BitWriter.lean` produces the same bytes for every writer case, and the
reader model (`decStream`: header limits, partition sizes from `partition_bounds`, padding) decodes every
stream's bytes to its header and residuals, and `putVarint`/`getVarint` agree with every varint case. That ties
the hand-transcribed models to the shipped code on these inputs: accumulator arithmetic, word emission, both Rice
paths, escapes, partition bounds, padding and varints. -/
namespace Morlet.BitstreamModelCheck
open Morlet.Bitstream Morlet.BitWriter

def hexDigit (c : Char) : IO Nat :=
  if '0' ≤ c ∧ c ≤ '9' then pure (c.toNat - '0'.toNat)
  else if 'a' ≤ c ∧ c ≤ 'f' then pure (c.toNat - 'a'.toNat + 10)
  else throw (IO.userError s!"bad hex digit {repr c}")

/-- Lowercase hex, two digits per byte; anything else is an error, so a damaged fixture cannot pass as other bytes. -/
def hexBytes (s : String) : IO (List Nat) := do
  let ds ← s.toList.mapM hexDigit
  if ds.length % 2 != 0 then throw (IO.userError s!"odd-length hex ({ds.length} digits)")
  pure ((List.range (ds.length / 2)).map fun i => ds[2 * i]! * 16 + ds[2 * i + 1]!)

def num (t : String) : IO Nat :=
  match t.toNat? with
  | some v => pure v
  | none => throw (IO.userError s!"bad number {t}")

/-- A signed integer input; only its count is used. -/
def int (t : String) : IO Unit :=
  match t.toInt? with
  | some _ => pure ()
  | none => throw (IO.userError s!"bad integer {t}")

def parseOp (t : String) : IO Op :=
  match t.splitOn ":" with
  | ["p", v, n] => return .put (← num v) (← num n)
  | ["r", v, k] => return .rice (← num v) (← num k)
  | _ => throw (IO.userError s!"bad op {t}")

def rest (lines : Array String) (i : Nat) (name : String) : IO (List String) := do
  match (lines[i]!).splitOn " " with
  | k :: vs => if k == name then pure (vs.filter (· ≠ "")) else throw (IO.userError s!"expected {name} at line {i}")
  | [] => throw (IO.userError s!"bad line {i}")

/-- Checks every case; returns the numbers of writer, stream and varint cases checked. -/
def check (path : System.FilePath) : IO (Nat × Nat × Nat) := do
  let lines := ((← IO.FS.readFile path).splitOn "\n").toArray
  let mut i := 1
  let mut writers := 0
  let mut streams := 0
  let mut varints := 0
  while i < lines.size && lines[i]! != "" do
    if lines[i]! == "writer" then
      let ops ← (← rest lines (i + 1) "ops").mapM parseOp
      let bytes ← hexBytes ((← rest lines (i + 2) "bytes").headD "")
      if finish (run empty ops) != bytes then
        throw (IO.userError s!"writer case {writers}: model bytes differ from Rust")
      writers := writers + 1
      i := i + 3
    else if lines[i]!.startsWith "varint " then
      let some (v, bytes) := (match (lines[i]!).splitOn " " with
        | ["varint", v, b] => some (v, b)
        | _ => none) | throw (IO.userError s!"bad varint line {i}")
      let v ← num v
      let bytes ← hexBytes bytes
      if putVarint v != bytes || getVarint bytes != some (v, []) then
        throw (IO.userError s!"varint {v}: model differs from Rust")
      varints := varints + 1
      i := i + 1
    else if lines[i]! == "stream" then
      let xs ← rest lines (i + 1) "x"
      xs.forM int
      let n := xs.length
      let res ← (← rest lines (i + 2) "res").mapM num
      let bits := bytesBits (← hexBytes ((← rest lines (i + 3) "bytes").headD ""))
      -- the header as the first seven bits, read independently of `decStream`
      let some (order, porder) := (do
          let (o, t) ← get 3 bits
          let (p, _) ← get 4 t
          pure (o, p)) | throw (IO.userError s!"stream case {streams}: no header")
      if decStream n bits != some (order, porder, res) then
        throw (IO.userError s!"stream case {streams} (n={n}): model does not decode Rust's bytes to the residuals")
      streams := streams + 1
      i := i + 4
    else throw (IO.userError s!"bad case line {i}")
  pure (writers, streams, varints)

-- Not imported by `Morlet`: Lake does not track the fixture file, so CI runs this file directly from `formal/lean`
-- (`lake env lean Morlet/BitstreamModelCheck.lean`), which always re-reads the fixture. Any difference is an error.
#eval show IO Unit from do
  let c ← check "../../testdata/bitstream-model/v1.txt"
  if c != (23, 8, 17) then throw (IO.userError s!"expected 23 writer, 8 stream and 17 varint cases, checked {c}")

end Morlet.BitstreamModelCheck
