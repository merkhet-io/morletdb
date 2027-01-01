import Morlet.FftDft

/-! # The FFT model against Rust's `fft`, bit for bit (issue #740)

A test, not a proof. `testdata/fft-model/v1.txt` holds inputs, the twiddle table and the outputs of
`morlet_core::envelope::fft` as f64 bits; the Rust test `fft_matches_the_lean_model_fixture` fails unless Rust's bit
reversal and stages, given the recorded table, still produce the recorded outputs. This file evaluates the Lean model on the same inputs and table, over Lean's `Float` (IEEE
binary64): `Fft.fftNew` with `Fft.rustButterfly` and Lean's `+ - *`, bit reversal by `FftDft.rev` (Rust uses an
in-place swap loop), and division by `n` for the inverse. The build fails unless every output bit matches. That ties
the hand-transcribed model to the shipped code on these inputs: index arithmetic, loop structure, evaluation order
of each butterfly and the permutation. It does not validate the recorded `sin_cos` values (both sides read the table from the file).

The model stores arrays as functions, so evaluating it costs about `n^3`; the fixture has the power-of-two sizes 1 to 2^7. -/
namespace Morlet.FftModelCheck
open Morlet.Fft Morlet.FftDft

def hexVal (c : Char) : Nat := if c.isDigit then c.toNat - '0'.toNat else c.toNat - 'a'.toNat + 10

/-- Concatenated 16-digit hex words as doubles. -/
def words (s : String) : Array Float :=
  let cs := s.toList.toArray
  (Array.range (cs.size / 16)).map fun i =>
    Float.ofBits (UInt64.ofNat ((List.range 16).foldl (fun acc j => acc * 16 + hexVal cs[i * 16 + j]!) 0))

/-- The model's outputs (re, im) for one case. -/
def model (m : Nat) (inverse : Bool) (re im cos sin : Array Float) : Array (UInt64 × UInt64) :=
  let n := 2 ^ m
  let x : Arr (Float × Float) := fun j => (re[j]!, im[j]!)
  let table : Nat → Float × Float := fun j => (cos[j]!, sin[j]!)
  let post : Arr (Float × Float) → Arr (Float × Float) :=
    if inverse then fun z j => ((z j).1 / n.toFloat, (z j).2 / n.toFloat) else id
  let y := fftNew (rustButterfly (· + ·) (· - ·) (· * ·)) table m (fun z j => z (rev m j)) post x
  (Array.range n).map fun j => ((y j).1.toBits, (y j).2.toBits)

def field (lines : Array String) (i : Nat) (name : String) : IO (Array Float) := do
  match (lines[i]!).splitOn " " with
  | [k, v] => if k == name then pure (words v) else throw (IO.userError s!"expected {name} at line {i}")
  | [k] => if k == name then pure #[] else throw (IO.userError s!"expected {name} at line {i}")
  | _ => throw (IO.userError s!"bad line {i}")

/-- Checks every case; returns the number checked. -/
def check (path : System.FilePath) : IO Nat := do
  let lines := ((← IO.FS.readFile path).splitOn "\n").toArray
  let mut i := 1
  let mut cases := 0
  while i + 6 < lines.size do
    let some (n, inv) := (match (lines[i]!).splitOn " " with
      | ["case", n, "0"] => some (n.toNat!, false)
      | ["case", n, "1"] => some (n.toNat!, true)
      | _ => none) | throw (IO.userError s!"bad case line {i}: expected `case n 0|1`")
    let expected := ([1, 2, 4, 8, 16, 32, 64, 128].flatMap fun n => [(n, false), (n, true)])[cases]?
    if expected != some (n, inv) then
      throw (IO.userError s!"case {cases} is (n={n}, inverse={inv}), expected {expected}")
    let m := n.log2
    if 2 ^ m != n then throw (IO.userError s!"size {n} is not a power of two")
    let re ← field lines (i + 1) "in_re"
    let im ← field lines (i + 2) "in_im"
    let cos ← field lines (i + 3) "cos"
    let sin ← field lines (i + 4) "sin"
    let ore ← field lines (i + 5) "out_re"
    let oim ← field lines (i + 6) "out_im"
    let got := model m inv re im cos sin
    for j in [0:n] do
      if got[j]! != (ore[j]!.toBits, oim[j]!.toBits) then
        throw (IO.userError s!"n={n} inverse={inv} position {j}: model differs from Rust")
    cases := cases + 1
    i := i + 7
  pure cases

-- Not imported by `Morlet`: Lake does not track the fixture file, so CI runs this file directly from `formal/lean`
-- (`lake env lean Morlet/FftModelCheck.lean`), which always re-reads the fixture. Any difference is an error.
#eval show IO Unit from do
  let c ← check "../../testdata/fft-model/v1.txt"
  if c != 16 then throw (IO.userError s!"expected 16 fixture cases, checked {c}")

end Morlet.FftModelCheck
