# Impedance: copper thickness in the coupled pair and the grounded CPW

`docs/constraints.md` (C.1 to C.5) is the full record of pcbc's impedance closed forms, in `src/pcbc/stackup.py`. This
page records one change to two of them, the thickness corrections of 2026-10-26, and the openEMS table they are held
to. `tests/test_impedance.py` pins every row below. `tools/mutate_impedance.py` applies 13 mutations, and the tests
catch all 13.

## What was wrong

The openEMS study of 2026-10-26 (openEMS 0.37.0) ran each geometry with PEC strips of their real thickness. It used
the MSL port's telegrapher extraction (termination independent), at 16 cells across the strip; going to 24 cells moved
the result −0.1 % on microstrip and −0.5 % on CPWG. Against it:

- The **coupled pair** read +6.5 to +11.9 % high.
- The **grounded CPW** read +5.5 to +12.5 % high.
- The **coupling coefficient** k = (Ze − Zo)/(Ze + Zo) read 21 to 70 % low.

The zero-thickness twin of each geometry agreed to 0.3 to 0.6 %, so all of the error came from how thickness was
handled:

- **The pair** took C.1's thickness-corrected single line (`z0`, `eeff`) and put it into the even/odd Q-terms at the
  bare `u = w/h`. That widens both modes alike. A thick strip's extra odd-mode capacitance is mostly between the two
  sidewalls across the gap, so Zo read high and Ze read low.
- **The CPWG** had no thickness term at all (`t = 0`).

## The corrections

### Coupled microstrip (C.3)

- **Zero-thickness pair:** the static even/odd forms pcbc already had (H&J's single line under Kirschning and Jansen's
  Q1 to Q10; Kirschning and Jansen, IEEE MTT-32(1):83-90, 1984).
- **Thickness:** Jansen's even/odd widths (IEEE MTT-26(2):75-82, 1978):

      dt   = (t/h) / (g er)
      du_e = du (1 − 0.5 exp(−0.69 du/dt))
      du_o = du_e + dt

  `du` is C.1's Hammerstad-Jensen widening `_hj_du(u, t/h, er)`.
- **Assembly:** as Hammerstad and Jensen assemble the single strip.
  - Each mode's impedance is the zero-thickness form at its dielectric-filled width: `Ze = Ze0(u_e(er))`,
    `Zo = Zo0(u_o(er))`.
  - Each mode's permittivity also carries the air-filled widening: `eps_m = eps_m0(u_m(er)) (Za_m(u_m(1)) / Za_m(u_m(er)))^2`.
  - The gap is not narrowed.
- **The pulled-apart limit:** at `g → ∞` the pair is H&J's own single strip `Z01(ur)/sqrt(eeff(ur))`.
  - C.1's `microstrip()` keeps KiCad's `q_t` term on top of that, which reads 1.5 % higher at the 7628 50 Ω width.
  - C.1 is unchanged here: its z_bias_se was fitted to it, and it is already +0.8 to +2.8 % against openEMS.
- **Rejected assembly:** pcbc does not copy KiCad's assembly as I read it: a zero-thickness reference line at the bare
  width, with `q_t` taken at each mode's width. It read Ze +6 to +13 % and Zo up to +16 % on these rows.

### Grounded CPW (C.5)

- **Zero thickness:** Ghione-Naldi, as before. The line is an air half over the copper `q1 = K(k1)/K(k1')` and a
  dielectric half to the plane `er q3`.
- **Thickness:** the sidewalls face each other across the slot, above the substrate, so their capacitance is in air.
  pcbc widens the air half only, using Gupta's edge widening (Gupta, Garg, Bahl and Bhartia, *Microstrip Lines and
  Slotlines*, 2nd ed. 1996, ch. 7; Simons, *Coplanar Waveguide Circuits*, 2001, section 2.2):

      D   = (1.25 t/π)(1 + ln(4π w/t))
      k1e = (w + D)/(w + 2s − D)        (strip and ground edges each move out D/2)
      C/2e0 = q1(k1e) + er q3(k3),   Ca/2e0 = q1(k1e) + q3(k3),   eeff = C/Ca,   Z0 = (η0/2)/sqrt((q1e + er q3)(q1e + q3))

- **Rejected forms:**

  | Form | Against openEMS |
  |---|---|
  | Gupta's own CPW recipe: also narrow the dielectric half, then lower eeff by `0.7(eeff − 1)(t/W)/(K/K' + 0.7 t/W)` | −5 to −12 %. That counts the air capacitance twice. |
  | Widening only the strip, slot `s − D/2` | +2.2 to +8.8 % |

- **Slot floor:** where `D` would close the slot (`s − D < 0.05 s`, far outside Gupta's `t ≪ s`), the slot is held at
  `0.05 s`. A width solve then stays monotone instead of raising.

### Re-fitting JLC's z_bias

**Single-ended.** The single-ended formula did not change, so z_bias_se did not change.

**Differential.** z_bias_diff was re-fitted the same way as before: the geometric mean over each stackup's two JLC
differential rows.

| stackup | z_bias_diff before | after | JLC 90 row reads (before → after) | JLC 100 row reads (before → after) |
|---|---|---|---|---|
| 7628 | 0.8532 | 0.8836 | 89.27 → 89.55 (−0.81 → −0.50 %) | 100.82 → 100.50 (+0.82 → +0.50 %) |
| 1080 | 0.8308 | 0.8842 | 92.49 → 92.26 (+2.77 → +2.51 %) | 97.30 → 97.56 (−2.70 → −2.44 %) |
| 3313, 2116 (interpolated) | 0.842 | 0.8839 | – | – |

- **JLC's rows:** every row reads closer to JLC than before.
- **The two fits converge:** they now agree to 0.07 %, where before they were 2.7 % apart. z_bias_diff / z_bias_se is
  0.966 on 7628 and 0.986 on 1080. What is left in the bias is the mask and etch it was meant to hold, not thickness.
- **Synthesised widths:**
  - node's 90 Ω pair moves from 0.2288 to **0.2303** mm. JLC's row is 0.2332, so the gap to it shrinks from −1.9 % to
    −1.2 %.
  - The 7628 100 Ω pair moves from 0.1759 to **0.1746** mm (row 0.1722: +2.1 → +1.4 %).
  - On 1080, 90 Ω at gap 0.09 is 0.0957 mm (was 0.0958).
  - On 2 layers, the pair-fit clamp's printed impedance at 0.127/0.127 goes from 140.05 to **119.25 Ω**.
    openEMS reads 125.17 Ω, which is outside the formula's range (u = g = 0.083).
- **CPWG widths:** a 2-layer 50 Ω CPWG at gap 0.2 is now 0.9881 mm (was 1.1992).

## Before and after against openEMS

- **err** = (formula − openEMS) / openEMS.
- **Bare** is the formula; **reported** is the formula × the stackup's z_bias. "Mask" is openEMS with a solder mask of
  εr 3.8, 0.02 mm over the substrate and 0.0127 mm over the copper. These are Polar's defaults, assumed, because JLC
  publishes none.
- The microstrip rows did not change; they are listed for completeness.

| case | in the formula's range | bare before | bare after | openEMS bare | err before | err after | reported before | reported after | openEMS + mask | before | after |
|---|---|---|---|---|---|---|---|---|---|---|---|
| ms_2l_w2.8 | yes | 49.96 | 49.96 | 49.58 | +0.8 % | +0.8 % | 49.96 | 49.96 | 49.51 | +0.9 % | +0.9 % |
| ms_2l_w0.3 | yes | 123.09 | 123.09 | 122.04 | +0.9 % | +0.9 % | 123.09 | 123.09 | – | – | – |
| ms_2l2oz_w1.0 | yes | 80.59 | 80.59 | 79.81 | +1.0 % | +1.0 % | 80.59 | 80.59 | 78.92 | +2.1 % | +2.1 % |
| cpwg_2l_w1.0_g0.2 | yes | 53.14 | 49.81 | 50.38 | +5.5 % | **−1.1 %** | 53.14 | 49.81 | 48.74 | +9.0 % | +2.2 % |
| pair_2l_w0.127_s0.127 | **no** (u, g 0.083 < 0.1) | 140.05 | 119.25 | 125.17 | +11.9 % | −4.7 % | 140.05 | 119.25 | – | – | – |
| ms_4l7628_w0.3244 | yes | 54.66 | 54.66 | 53.98 | +1.3 % | +1.3 % | 50.00 | 50.00 | 52.62 | −5.0 % | −5.0 % |
| ms_4l7628_w0.15 | yes | 78.08 | 78.08 | 76.57 | +2.0 % | +2.0 % | 71.42 | 71.42 | 73.20 | −2.4 % | −2.4 % |
| pair_4l7628_w0.2332_s0.15 | yes | 104.64 | 101.35 | 98.28 | +6.5 % | **+3.1 %** | 89.27 | 89.55 | 93.10 | −4.1 % | −3.8 % |
| pair_4l7628_w0.1722_s0.15 | yes | 118.17 | 113.74 | 110.07 | +7.4 % | **+3.3 %** | 100.82 | 100.50 | 103.72 | −2.8 % | −3.1 % |
| cpwg_4l7628_w0.3_g0.15 | yes | 54.72 | 50.57 | 48.65 | +12.5 % | **+3.9 %** | 50.05 | 46.26 | 46.58 | +7.5 % | −0.7 % |
| ms_4l1080_w0.1176 | yes | 55.75 | 55.75 | 54.22 | +2.8 % | +2.8 % | 50.00 | 50.00 | 50.97 | −1.9 % | −1.9 % |
| pair_4l1080_w0.09_s0.09 | yes | 111.33 | 104.34 | 100.07 | +11.3 % | **+4.3 %** | 92.49 | 92.26 | 90.13 | +2.6 % | +2.4 % |
| cpwg_4l1080_w0.15_g0.1 | **no** (s/h 1.31 > 1; `bare_z0` takes min(cpwg, microstrip) = cpwg) | 48.94 | 45.71 | 44.50 | +10.0 % | +2.7 % | 43.89 | 40.99 | 41.56 | +5.6 % | −1.4 % |

**Bare formula against bare openEMS:**
- Before: n = 13, range +0.8 to +12.5 %.
- After: range −4.7 to +4.3 %. Every row, in range or not, is within ±5 %.

**Reported against openEMS with mask:**
- Before: n = 11, range −5.0 to +9.0 %.
- After: range −5.0 to +2.4 %.
- The −5.0 % row is the 7628 50 Ω microstrip. Neither its formula nor its bias changed. There, JLC's 50 Ω sits below
  the openEMS mask model's 52.6 Ω: JLC models more than this mask does.

**Mode permittivities** (in-range rows): eps_e is within ±1.6 % of openEMS and eps_o within −2.3 to −4.6 %; before,
both were 2 to 12 % high. The CPWG eeff is within −1.7 to +1.1 %.

### The coupling coefficient

| pair | k before | k after | openEMS k | err before | err after | Zo after vs openEMS |
|---|---|---|---|---|---|---|
| 7628, w 0.2332, s 0.15 | 0.1712 | 0.1902 | 0.2163 | −20.8 % | −12.1 % | +3.1 % |
| 7628, w 0.1722, s 0.15 | 0.1804 | 0.2037 | 0.2319 | −22.2 % | −12.2 % | +3.3 % |
| 1080, w 0.09, s 0.09 | 0.0954 | 0.1319 | 0.1747 | −45.4 % | −24.5 % | +4.3 % |
| 7628, w 0.15, s 0.45 | 0.0486 | 0.0640 | 0.0725 | −32.9 % | −11.7 % | +0.2 % |
| 7628, w 0.15, s 1.0 | 0.0064 | 0.0176 | 0.0209 | −69.6 % | −16.0 % | −0.3 % |
| 7628, w 0.2332, s 0.15, t = 0 | 0.1860 | 0.1860 | 0.1857 | +0.1 % | +0.1 % | +0.3 % |
| 2L, w 0.127, s 0.127 (out of range) | 0.5165 | 0.5892 | 0.5743 | −10.1 % | +2.6 % | −4.7 % |

**k still reads low**, by 12 to 25 % in range:
- **Why:** k is a small difference of two large numbers. Ze is still 1.0 to 4.5 % low and Zo −0.3 to +4.3 %, and
  that is inside the impedance band but large for k.
- **The worst row:** 1080, where t/h = 0.46, far past the thin-strip assumption of both widening terms.
- **Using it:** a crosstalk rule cannot use this k as a bound that never reads low. It needs a stated margin: dividing
  by 0.75 covers every row here. Or calibrate it against openEMS, as the planned `K/(1 + (d/h)^2)` keep-away was going
  to be.
- **No fitted fix:** I tried a sidewall term of 2 t/(g er), which is the parallel plate to the odd mode's electric wall
  at s/2. It brings k to −5 to −15 % and Zdiff to −0.8 to +2.1 %. It has no citation, so it is not used.

## Where the forms hold

| form | range | outside it |
|---|---|---|
| Coupled pair | 0.1 ≤ u, g ≤ 10 (Kirschning and Jansen); Jansen's widths assume t/h well under 1 (the 1080 rows have 0.46 and still land at +4.3 %) | c3_usb's floor pair (u = g = 0.083) reads −4.7 %; its eps_o (1.77 against 2.48) is wrong and nothing uses it |
| Grounded CPW | s/h ≤ 1 (Ghione-Naldi); t ≪ s (Gupta: these rows have t/s 0.18 to 0.35) | `bare_z0` takes min(cpwg, microstrip) past s/h = 1; the slot floor above past t ≈ s |

Not checked: stripline (C.4; no example routes between planes), the interpolated 3313/2116 bias, and 2 oz pairs or
CPWG (no openEMS row; the forms carry t, but nothing measures them at 70 µm).
