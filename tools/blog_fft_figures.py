"""Generates the six inline SVG figures of docs/blog-fft-bit-for-bit.html (dark site palette).

    python3 tools/blog_fft_figures.py figures.json   # writes {name: "<figure>...</figure>"}

The figures were pasted into the post from this output; the 8-point flow graph and the loop-order figure follow
the loop structure of morlet_core::envelope::fft.
"""
import math, json, sys
INK, MUTED, LINE, GREEN, GREEN2, OLD, PANEL = "#e4e8e6", "#8a9793", "#24302e", "#a8df73", "#5fa03a", "#7f8c8a", "#101714"
FONT = "font:12px system-ui,-apple-system,sans-serif"
MONO = "font-family:ui-monospace,SFMono-Regular,Consolas,monospace"

def svg(fid, w, h, title, desc, body):
    return (f'<figure class="chart" style="margin:28px 0"><svg viewBox="0 0 {w} {h}" width="100%" role="img" '
            f'aria-labelledby="{fid}t {fid}d" style="display:block;{FONT}"><title id="{fid}t">{title}</title>'
            f'<desc id="{fid}d">{desc}</desc>{body}</svg>')

def cap(text):
    return (f'<figcaption style="font:11px/1.6 ui-monospace,monospace;color:{MUTED};letter-spacing:.3px;'
            f'margin-top:10px">{text}</figcaption></figure>')

def t(x, y, s, fill=INK, anchor="start", size=None, mono=False, weight=None):
    st = []
    if size: st.append(f"font-size:{size}px")
    if mono: st.append(MONO)
    if weight: st.append(f"font-weight:{weight}")
    style = f' style="{";".join(st)}"' if st else ""
    return f'<text x="{x:.1f}" y="{y:.1f}" fill="{fill}" text-anchor="{anchor}"{style}>{s}</text>'

def ln(x1, y1, x2, y2, c=MUTED, w=1.5, extra=""):
    return f'<line x1="{x1:.1f}" y1="{y1:.1f}" x2="{x2:.1f}" y2="{y2:.1f}" stroke="{c}" stroke-width="{w}" stroke-linecap="round"{extra}/>'

def arrow_defs(fid, color):
    return (f'<defs><marker id="{fid}" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="7" markerHeight="7" '
            f'orient="auto-start-reverse"><path d="M0,0 L10,5 L0,10 z" fill="{color}"/></marker></defs>')

# ---------- Figure 1: signal -> spectrum
def fig_signal():
    w, h = 680, 190
    b = [arrow_defs("a1", MUTED)]
    # waveform
    x0, x1, yc, amp = 20, 290, 85, 52
    pts = []
    for i in range(400):
        u = i / 399
        v = 0.75 * math.sin(2 * math.pi * 3 * u) + 0.35 * math.sin(2 * math.pi * 11 * u)
        pts.append(f"{x0 + u * (x1 - x0):.1f},{yc - v * amp:.1f}")
    b.append(ln(x0, yc, x1, yc, LINE, 1))
    b.append(f'<polyline points="{" ".join(pts)}" fill="none" stroke="{INK}" stroke-width="1.6" stroke-linejoin="round"/>')
    b.append(t((x0 + x1) / 2, 165, "a window of samples (time)", MUTED, "middle"))
    # arrow
    b.append(f'<path d="M305,85 H375" stroke="{MUTED}" stroke-width="1.5" marker-end="url(#a1)"/>')
    b.append(t(340, 75, "FFT", GREEN, "middle", 13, weight=600))
    # spectrum
    sx0, sx1, base = 395, 660, 140
    b.append(ln(sx0, base, sx1, base, LINE, 1))
    nb = 17
    bw = (sx1 - sx0) / nb
    for f in range(nb):
        mag = {3: 0.75, 11: 0.35}.get(f, 0.03 + 0.02 * ((f * 7) % 3))
        hgt = mag * 105
        x = sx0 + f * bw + 2
        col = GREEN if f in (3, 11) else OLD
        b.append(f'<g><title>frequency {f}: strength {mag:.2f}</title><rect x="{x:.1f}" y="{base - hgt:.1f}" width="{bw - 4:.1f}" height="{hgt:.1f}" rx="2" fill="{col}"/></g>')
    b.append(t(sx0 + 3.5 * bw, base - 0.75 * 105 - 8, "3 cycles", INK, "middle", 11))
    b.append(t(sx0 + 11.5 * bw, base - 0.35 * 105 - 8, "11 cycles", INK, "middle", 11))
    b.append(t((sx0 + sx1) / 2, 165, "how strong each frequency is", MUTED, "middle"))
    return svg("f1", w, h, "What a Fourier transform does",
               "Left, a waveform made of two sine waves, one with 3 cycles per window and a weaker one with 11. Right, its spectrum: two tall bars at 3 and 11, the other frequencies near zero.",
               "".join(b)) + cap("Figure 1. A Fourier transform turns a window of samples into the strength of each frequency. This window holds a strong wave with 3 cycles and a weaker one with 11.")

# ---------- Figure 2: one butterfly
def fig_butterfly():
    w, h = 680, 250
    b = [arrow_defs("a2", MUTED)]
    ya, yb = 60, 180
    xl, xm, xr = 80, 195, 415
    # nodes
    for y, lab in ((ya, "a"), (yb, "b")):
        b.append(f'<circle cx="{xl}" cy="{y}" r="5" fill="{INK}"/>'); b.append(t(xl - 16, y + 5, lab, INK, "end", 16, weight=600))
    # multiply by w box
    b.append(ln(xl + 6, yb, xm - 24, yb, MUTED, 1.5))
    b.append(f'<circle cx="{xm}" cy="{yb}" r="22" fill="{PANEL}" stroke="{GREEN}" stroke-width="1.8"/>')
    b.append(t(xm, yb + 5, "× w", GREEN, "middle", 14, weight=600))
    # wings
    b.append(ln(xl + 6, ya, xr - 8, ya, MUTED, 1.8, f' marker-end="url(#a2)"'))
    b.append(ln(xl + 6, ya, xr - 8, yb - 3, MUTED, 1.8, f' marker-end="url(#a2)"'))
    b.append(ln(xm + 22, yb - 6, xr - 8, ya + 3, GREEN, 1.8, f' marker-end="url(#a2)"'))
    b.append(ln(xm + 22, yb, xr - 8, yb, GREEN, 1.8, f' marker-end="url(#a2)"'))
    b.append(t(xr - 40, yb + 20, "−", GREEN, "middle", 16, weight=600))
    b.append(t(300, ya - 12, "add", MUTED, "middle", 11)); b.append(t(330, yb + 22, "subtract", MUTED, "middle", 11))
    for y, lab in ((ya, "a + w·b"), (yb, "a − w·b")):
        b.append(f'<circle cx="{xr}" cy="{y}" r="5" fill="{INK}"/>'); b.append(t(xr + 14, y + 5, lab, INK, "start", 15, weight=600))
    # unit circle inset
    cx, cy, r = 610, 104, 42
    th = math.radians(50)
    b.append(f'<circle cx="{cx}" cy="{cy}" r="{r}" fill="none" stroke="{LINE}" stroke-width="1.5"/>')
    b.append(ln(cx - r - 6, cy, cx + r + 6, cy, LINE, 1)); b.append(ln(cx, cy - r - 6, cx, cy + r + 6, LINE, 1))
    px, py = cx + r * math.cos(th), cy - r * math.sin(th)
    b.append(ln(cx, cy, px, py, GREEN, 1.6)); b.append(f'<circle cx="{px:.1f}" cy="{py:.1f}" r="4.5" fill="{GREEN}"/>')
    b.append(f'<path d="M{cx + 16},{cy} A16,16 0 0 0 {cx + 16 * math.cos(th):.1f},{cy - 16 * math.sin(th):.1f}" fill="none" stroke="{MUTED}" stroke-width="1.2"/>')
    b.append(t(cx + 21, cy - 5, "θ", MUTED, "start", 11))
    b.append(t(px + 7, py - 6, "w", GREEN, "start", 13, weight=600))
    b.append(t(cx, cy + r + 24, "w = cos θ + i·sin θ", MUTED, "middle", 11, mono=True))
    return svg("f2", w, h, "One butterfly",
               "Two inputs, a and b. b is multiplied by the twiddle w. The outputs are a plus w times b, and a minus w times b. The four crossing lines look like a butterfly's wings. An inset shows w as a point on the unit circle at angle theta: w equals cos theta plus i sin theta.",
               "".join(b)) + cap("Figure 2. One butterfly. b is turned by the twiddle w, then added to a and subtracted from a. The twiddle is a point on a circle, so the code needs its cosine and sine.")

# ---------- Figure 3: 8-point flow graph
def fig_flow():
    n, m = 8, 3
    w, h = 680, 360
    cols = [110, 265, 420, 575]
    top, dy = 62, 36
    ys = [top + i * dy for i in range(n)]
    rev = lambda i: int(format(i, "03b")[::-1], 2)
    b = []
    labels = ["stage 1 · blocks of 2", "stage 2 · blocks of 4", "stage 3 · one block of 8"]
    for s in range(m):
        xm = (cols[s] + cols[s + 1]) / 2
        b.append(t(xm, 30, labels[s], MUTED, "middle", 11))
        length, half = 2 << s, 1 << s
        for start in range(0, n, length):
            b.append(f'<rect x="{cols[s] + 8}" y="{ys[start] - 14}" width="{cols[s + 1] - cols[s] - 16}" height="{ys[start + length - 1] - ys[start] + 28}" rx="6" fill="{PANEL}" stroke="{LINE}"/>')
        for start in range(0, n, length):
            for k in range(half):
                i, j = start + k, start + k + half
                x1, x2 = cols[s] + 6, cols[s + 1] - 6
                tw = f"w = e^(−2πi·{k}/{length})"
                g = [f'<g><title>butterfly: positions {i} and {j}, twiddle index {k} of block size {length}</title>']
                g.append(ln(x1, ys[i], x2, ys[i], MUTED, 1.3))
                g.append(ln(x1, ys[j], x2, ys[j], GREEN, 1.3))
                g.append(ln(x1, ys[i], x2, ys[j], MUTED, 1.3))
                g.append(ln(x1, ys[j], x2, ys[i], GREEN, 1.3))
                g.append('</g>'); b.append("".join(g))
    for c in cols:
        for y in ys:
            b.append(f'<circle cx="{c}" cy="{y}" r="3.5" fill="{INK}"/>')
    for i, y in enumerate(ys):
        b.append(t(cols[0] - 14, y + 4, f"x{rev(i)}", INK, "end", 12, mono=True))
        b.append(t(cols[0] - 52, y + 4, format(rev(i), "03b"), MUTED, "end", 10, mono=True))
        b.append(t(cols[-1] + 14, y + 4, f"X{i}", INK, "start", 12, mono=True))
    b.append(t(cols[0] - 33, ys[-1] + 38, "inputs, bit-reversed", MUTED, "middle", 10))
    b.append(t(cols[-1] + 24, ys[-1] + 38, "frequencies", MUTED, "middle", 10))
    return svg("f3", w, h, "An 8-point FFT as three stages of butterflies",
               "Eight inputs in bit-reversed order (x0, x4, x2, x6, x1, x5, x3, x7) pass through three stages. Stage 1 pairs neighbours in blocks of 2, stage 2 pairs values two apart in blocks of 4, stage 3 pairs values four apart in one block of 8. The outputs are the frequencies X0 to X7. Green lines carry the value that is turned by a twiddle.",
               "".join(b)) + cap("Figure 3. An 8-point FFT: three stages of four butterflies each, with the partners twice as far apart in every stage. The inputs are first reordered by reversing the bits of their position (x4 = 100 goes where 001 would be). Green lines carry the value turned by a twiddle.")

# ---------- Figure 4: loop order
def fig_order():
    n, length, half = 16, 4, 2
    w, h = 680, 300
    x0, cw, ch = 150, 26, 30
    rows = [("Before", "one twiddle at a time", 58), ("After", "one block at a time", 198)]
    old, new = {}, {}
    step = 0
    for k in range(half):
        for start in range(0, n, length):
            step += 1; old[start + k] = old[start + k + half] = (step, k)
    step = 0
    for start in range(0, n, length):
        for k in range(half):
            step += 1; new[start + k] = new[start + k + half] = (step, k)
    b = [arrow_defs("a4o", OLD), arrow_defs("a4n", GREEN)]
    for (name, sub, y), order in zip(rows, (old, new)):
        b.append(t(20, y + 14, name, INK, "start", 14, weight=600)); b.append(t(20, y + 32, sub, MUTED, "start", 11))
        for i in range(n):
            s, k = order[i]
            blk = i // length
            fill = "#17211c" if blk % 2 == 0 else PANEL
            x = x0 + i * cw
            col = (OLD if k == 0 else "#b9c3c1") if name == "Before" else GREEN
            b.append(f'<g><title>position {i}: visited in butterfly {s} (twiddle index {k})</title><rect x="{x + 1}" y="{y}" width="{cw - 2}" height="{ch}" rx="3" fill="{fill}" stroke="{LINE}"/>'
                     f'{t(x + cw / 2, y + 20, str(s), col, "middle", 12, mono=True, weight=600)}</g>')
        for blk in range(n // length):
            xb = x0 + blk * length * cw
            b.append(t(xb + length * cw / 2, y - 8, f"block {blk + 1}", MUTED, "middle", 10))
        if name == "Before":
            b.append(f'<path d="M{x0},{y + ch + 18} H{x0 + n * cw}" stroke="{OLD}" stroke-width="2" marker-end="url(#a4o)"/>')
            b.append(t(x0 + n * cw + 10, y + ch + 22, "sweep 1 (k = 0)", OLD, "start", 11))
            b.append(f'<path d="M{x0},{y + ch + 38} H{x0 + n * cw}" stroke="#b9c3c1" stroke-width="2" marker-end="url(#a4o)"/>')
            b.append(t(x0 + n * cw + 10, y + ch + 42, "sweep 2 (k = 1)", "#b9c3c1", "start", 11))
        else:
            b.append(f'<path d="M{x0},{y + ch + 18} H{x0 + n * cw}" stroke="{GREEN}" stroke-width="2" marker-end="url(#a4n)"/>')
            b.append(t(x0 + n * cw + 10, y + ch + 22, "one sweep", GREEN, "start", 11))
    return svg("f4", w, h, "The old and the new loop order in one stage",
               "Sixteen array positions in four blocks of four, for the stage with blocks of 4. Each cell shows in which butterfly it is visited. Before: butterflies 1 to 4 use twiddle 0 in each block, then butterflies 5 to 8 go back to the start for twiddle 1, so the stage sweeps the array twice. After: each block is finished before the next, so the stage sweeps the array once.",
               "".join(b)) + cap("Figure 4. The same eight butterflies in two orders. Before, the stage walked across the whole array once per twiddle: with blocks of 256 it came back 128 times. After, it finishes each block before moving on, so it walks across once while the block is still in the cache.")

# ---------- Figure 5: twiddle table on the circle
def fig_table():
    n = 16
    w, h = 680, 290
    cx, cy, r = 150, 140, 100
    b = []
    b.append(f'<circle cx="{cx}" cy="{cy}" r="{r}" fill="none" stroke="{LINE}" stroke-width="1.5"/>')
    b.append(ln(cx - r - 10, cy, cx + r + 10, cy, LINE, 1)); b.append(ln(cx, cy - r - 10, cx, cy + r + 10, LINE, 1))
    for j in range(n // 2):
        th = 2 * math.pi * j / n
        px, py = cx + r * math.cos(th), cy + r * math.sin(th)
        lx, ly = cx + (r + 18) * math.cos(th), cy + (r + 18) * math.sin(th)
        b.append(f'<g><title>table entry {j}: angle −2π·{j}/16, cos {math.cos(th):.3f}, sin {-math.sin(th):.3f}</title><circle cx="{px:.1f}" cy="{py:.1f}" r="5.5" fill="{GREEN}"/>'
                 f'{t(lx, ly + 4, str(j), INK, "middle", 11, mono=True)}</g>')
    b.append(t(cx, cy - r - 18, "table for n = 16", MUTED, "middle", 11))
    rows = [("blocks of 2", [0]), ("blocks of 4", [0, 4]), ("blocks of 8", [0, 2, 4, 6]), ("blocks of 16", list(range(8)))]
    x0, y0 = 330, 70
    b.append(t(x0, y0 - 24, "entries each stage reads", MUTED, "start", 11))
    for r_i, (lab, used) in enumerate(rows):
        y = y0 + r_i * 42
        b.append(t(x0, y + 5, lab, INK, "start", 12))
        for j in range(8):
            x = x0 + 110 + j * 26
            on = j in used
            b.append(f'<circle cx="{x}" cy="{y}" r="8" fill="{GREEN if on else "none"}" stroke="{GREEN if on else LINE}" stroke-width="1.5"/>')
            b.append(t(x, y + 4, str(j), PANEL if on else MUTED, "middle", 9, mono=True))
    b.append(t(x0, y0 + 4 * 42 + 6, "computed once per size and direction", MUTED, "start", 11))
    b.append(t(x0, y0 + 4 * 42 + 22, "with sin_cos, then only looked up", MUTED, "start", 11))
    return svg("f5", w, h, "The twiddle table",
               "Left, a circle with eight green points, the table entries 0 to 7 for n = 16, spaced by one sixteenth of a turn. Right, which entries each stage reads: blocks of 2 read entry 0; blocks of 4 read 0 and 4; blocks of 8 read 0, 2, 4 and 6; blocks of 16 read all eight.",
               "".join(b)) + cap("Figure 5. All twiddles of a transform are points on one circle. The table holds them once per size and direction; each stage reads every k-th entry. Before, the code computed them again with sin_cos in every stage, n − 1 times per transform.")

# ---------- Figure 6: E737 results
def fig_results():
    w, h = 680, 200
    x0, scale = 170, 5.6  # px per second
    groups = [("Wall time", 70.00, 46.31), ("Backend CPU", 63.14, 33.01)]
    b = []
    for v in (0, 20, 40, 60, 80):
        x = x0 + v * scale
        b.append(ln(x, 46, x, 180, LINE, 1)); b.append(t(x, 194, f"{v} s", MUTED, "middle", 10))
    # legend
    b.append(f'<rect x="{x0}" y="10" width="12" height="12" rx="2" fill="{OLD}"/>'); b.append(t(x0 + 18, 20, "before (main, 17c5bd82)", INK, "start", 11))
    b.append(f'<rect x="{x0 + 200}" y="10" width="12" height="12" rx="2" fill="{GREEN}"/>'); b.append(t(x0 + 218, 20, "after (#738)", INK, "start", 11))
    for g, (lab, before, after) in enumerate(groups):
        y = 56 + g * 64
        b.append(t(x0 - 14, y + 22, lab, INK, "end", 12))
        for i, (val, col, who) in enumerate(((before, OLD, "before"), (after, GREEN, "after"))):
            yy = y + i * 24
            wd = val * scale
            b.append(f'<g><title>{lab}, {who}: {val:.1f} s (median of 6 builds)</title><rect x="{x0}" y="{yy}" width="{wd:.1f}" height="18" rx="3" fill="{col}"/>'
                     f'{t(x0 + wd + 8, yy + 13, f"{val:.1f} s", INK, "start", 11)}</g>')
        ratio = before / after
        b.append(t(x0 + before * scale + 60, y + 25, f"{ratio:.2f}×", GREEN, "start", 13, weight=600))
    return svg("f6", w, h, "Full envelope build on a Raspberry Pi 3B+, before and after",
               "Median of six builds each. Wall time: 70.0 seconds before, 46.3 after, a speedup of 1.51 times. Backend CPU: 63.1 seconds before, 33.0 after, 48% less.",
               "".join(b)) + cap("Figure 6. E737, the confirmation run: one full envelope build of 26.7 million samples inside PostgreSQL on the Pi, median of six builds per version.")

figs = {"signal": fig_signal(), "butterfly": fig_butterfly(), "flow": fig_flow(), "order": fig_order(), "table": fig_table(), "results": fig_results()}
json.dump(figs, open(sys.argv[1], "w"))
