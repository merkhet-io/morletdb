//! B9.2 diagnosis tool (development diagnostic, decides nothing). Reads the B9 harness's chunk files (u32 LE
//! sample count, f64 LE quantum, the samples as f64 LE, repeated) and uses only grizzbit's public API, so the same
//! source builds against any arm's crate (`git archive` of the arm with this directory copied in, as `build.sh`
//! does for `b9codec`).
//!
//! - `b92tool layout FILE`: per configuration G21, each chunk's coding: chunk version, and for version 5 the
//!   correction mode, the index stream's predictor (fixed 0-4 or LPC) with LPC order, precision and shift, and
//!   the partition order. One JSON line with the counts per category.
//! - `b92tool decode PASSES CONFIG FILE`: encodes every chunk once in CONFIG (G1, G1+6, G21, G21+6), then
//!   PASSES times decodes every chunk, each timed on its own (as `b9codec speed`). Prints per pass the total decode
//!   time and, per category of `layout`, the summed time and samples. Each decode is checked by `to_bits`.
use grizzbit::{decode, encode_with, encode_with_float32, Format};
use std::collections::BTreeMap;
use std::io::{BufReader, Read};
use std::time::Instant;

fn chunks(path: &str) -> Vec<(Vec<f64>, f64)> {
    let mut r =
        BufReader::with_capacity(1 << 20, std::fs::File::open(path).expect("readable input"));
    let mut out = Vec::new();
    let mut head = [0u8; 12];
    loop {
        match r.read_exact(&mut head) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(e) => panic!("read: {e}"),
        }
        let n = u32::from_le_bytes(head[..4].try_into().unwrap()) as usize;
        let q = f64::from_le_bytes(head[4..].try_into().unwrap());
        let mut b = vec![0u8; 8 * n];
        r.read_exact(&mut b).expect("whole chunk");
        let x = b
            .chunks_exact(8)
            .map(|b| f64::from_le_bytes(b.try_into().unwrap()))
            .collect();
        out.push((x, q));
    }
    out
}

fn config(name: &str) -> (Format, bool) {
    match name {
        "G1" => (Format::Grizzbit1, false),
        "G1+6" => (Format::Grizzbit1, true),
        "G21" => (Format::Grizzbit21, false),
        "G21+6" => (Format::Grizzbit21, true),
        _ => panic!("config: G1, G1+6, G21 or G21+6"),
    }
}

fn enc(x: &[f64], q: f64, (format, f32k): (Format, bool)) -> Vec<u8> {
    if f32k {
        encode_with_float32(x, q, format)
    } else {
        encode_with(x, q, format)
    }
    .expect("valid chunk")
}

fn varint(b: &[u8], pos: &mut usize) -> u64 {
    let mut v = 0u64;
    let mut s = 0;
    loop {
        let c = b[*pos];
        *pos += 1;
        v |= ((c & 0x7f) as u64) << s;
        if c & 0x80 == 0 {
            return v;
        }
        s += 7;
    }
}

/// MSB-first bits of `b` from bit `pos`.
fn bits(b: &[u8], pos: &mut usize, n: u32) -> u64 {
    let mut v = 0u64;
    for _ in 0..n {
        let byte = b.get(*pos / 8).copied().unwrap_or(0);
        v = (v << 1) | ((byte >> (7 - *pos % 8)) & 1) as u64;
        *pos += 1;
    }
    v
}

/// The category of one chunk: `v<version>` for every chunk, and for version 5
/// `v5/m<mode>/<predictor>/p<porder>` with predictor `f<0-4>` or `lpc<order>`.
fn category(e: &[u8]) -> String {
    let b = &e[..e.len() - 4];
    if b[0] != 5 || b[1] != 1 {
        return format!("v{}", b[0]);
    }
    let mut pos = 2;
    varint(b, &mut pos);
    let flags = b[pos];
    pos += 1 + if flags & 1 != 0 { 17 } else { 9 };
    let len = varint(b, &mut pos) as usize;
    let s = &b[pos..pos + len];
    let mut bp = 0;
    let pred = bits(s, &mut bp, 3);
    let porder = bits(s, &mut bp, 4);
    let p = if pred == 7 {
        let order = bits(s, &mut bp, 5) + 1;
        format!("lpc{order:02}")
    } else {
        format!("f{pred}")
    };
    format!("v5/m{}/{p}/p{porder}", flags >> 1)
}

fn layout(path: &str) {
    let cs = chunks(path);
    let mut count: BTreeMap<String, usize> = BTreeMap::new();
    for (x, q) in &cs {
        *count
            .entry(category(&enc(x, *q, config("G21"))))
            .or_default() += 1;
    }
    let body: Vec<String> = count.iter().map(|(k, v)| format!("\"{k}\":{v}")).collect();
    println!(
        "{{\"file\":\"{path}\",\"chunks\":{},\"G21\":{{{}}}}}",
        cs.len(),
        body.join(",")
    );
}

fn decode_timed(passes: usize, cfg: &str, path: &str) {
    let cs = chunks(path);
    let c = config(cfg);
    let encoded: Vec<Vec<u8>> = cs.iter().map(|(x, q)| enc(x, *q, c)).collect();
    let cats: Vec<String> = encoded.iter().map(|e| category(e)).collect();
    for pass in 0..passes {
        let mut total = 0f64;
        let mut per: BTreeMap<&str, (f64, usize, usize)> = BTreeMap::new();
        for ((e, (x, _)), cat) in encoded.iter().zip(&cs).zip(&cats) {
            let t = Instant::now();
            let d = decode(e);
            let dt = t.elapsed().as_secs_f64();
            total += dt;
            let d = d.expect("decodable chunk");
            assert!(
                d.len() == x.len() && d.iter().zip(x).all(|(a, b)| a.to_bits() == b.to_bits()),
                "round trip"
            );
            let s = per.entry(cat).or_default();
            s.0 += dt;
            s.1 += x.len();
            s.2 += 1;
        }
        let n: usize = cs.iter().map(|c| c.0.len()).sum();
        let body: Vec<String> = per
            .iter()
            .map(|(k, (t, s, m))| format!("\"{k}\":{{\"s\":{t:e},\"samples\":{s},\"chunks\":{m}}}"))
            .collect();
        println!(
            "{{\"file\":\"{path}\",\"config\":\"{cfg}\",\"pass\":{pass},\"samples\":{n},\"decode_s\":{total:e},\"decode_msamples_s\":{},\"per\":{{{}}}}}",
            n as f64 / total / 1e6,
            body.join(",")
        );
    }
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    match a.first().map(String::as_str) {
        Some("layout") => layout(&a[1]),
        Some("decode") => decode_timed(a[1].parse().expect("passes"), &a[2], &a[3]),
        _ => panic!("usage: b92tool layout FILE | decode PASSES CONFIG FILE"),
    }
}
