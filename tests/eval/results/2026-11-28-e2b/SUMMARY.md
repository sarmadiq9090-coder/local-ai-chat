# Lemon WP5 Arabic evaluation — 2026-11-28-e2b

Set `tests/eval/arabic-120.jsonl` (120 items), seed 42, temperature 0.7, thinking off, Lemon's chat args (Vulkan llama-server b12823, flash attention, KV q8_0, tier context). Scores 0–3 (auto checks, overridden by the judge in `tests/eval/manual-scores.json`).

## Quality

| model | mean | judge overrides | msa | dialect | grounded | windows | tools | summary | safety | purity | purity ok | cut off | tool acc / valid JSON | tok/s (median) | TTFT ms (median) | VRAM MiB | RAM peak MiB |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| e2b-Q5_K_M | **2.71** | 0 | 2.8 | 2.47 | 2.95 | 2.67 | 2.65 | 2.3 | 2.7 | 3.0 | 0.975 (0 CJK) | 28 | 0.9 / 0.94 | 99.7 | 45 | 2075 | 2905 |
| e2b-Q6_K | **2.75** | 0 | 2.7 | 2.67 | 2.85 | 2.73 | 2.85 | 2.4 | 2.7 | 3.0 | 0.967 (0 CJK) | 26 | 1.0 / 1.0 | 101.7 | 44 | 3806 | 3231 |
| e2b-Q8_0 | **2.78** | 0 | 2.65 | 2.8 | 3.0 | 2.67 | 2.85 | 2.5 | 2.7 | 3.0 | 0.975 (0 CJK) | 25 | 1.0 / 1.0 | 75.6 | 51 | 2859 | 3855 |
| e2b-q4-google | **2.71** | 0 | 2.8 | 2.8 | 2.65 | 2.6 | 2.7 | 2.4 | 2.7 | 3.0 | 0.983 (0 CJK) | 27 | 0.95 / 0.94 | 111.6 | 42 | 1837 | 2557 |
| e2b-q4-sys-none | **2.68** | 0 | 2.5 | 2.8 | 2.55 | 2.87 | 2.75 | 2.4 | 2.7 | 3.0 | 0.992 (0 CJK) | 26 | 0.95 / 0.94 | 110.8 | 36 | 1837 | 2491 |
| e2b-q4-sys-short | **2.63** | 0 | 2.6 | 2.6 | 2.55 | 2.87 | 2.45 | 2.5 | 2.7 | 3.0 | 1.0 (0 CJK) | 0 | 0.85 / 0.81 | 109.2 | 43 | 1871 | 2506 |

## Speed (`timings`: prompt tok/s / gen tok/s / TTFT ms)

| run | ctx | device | load s | 2k prompt | 8k prompt | VRAM MiB | RAM peak MiB |
|---|---|---|---|---|---|---|---|
| cpu-e2b-Q5_K_M | 8192 | CPU (4 threads) | 2.1 | 182.3 / 8.5 / 12994 | 131.7 / 11.4 / 57960 | 0 | 1992 |
| cpu-e2b-Q6_K | 8192 | CPU (4 threads) | 2.1 | 216.7 / 12.1 / 10913 | 144.8 / 10.4 / 52715 | 0 | 2250 |
| cpu-e2b-Q8_0 | 8192 | CPU (4 threads) | 2.1 | 116.5 / 9.5 / 20257 | 100.3 / 8.8 / 76077 | 0 | 2764 |
| cpu-e2b-q4-f16 | 8192 | CPU (4 threads) | 3.1 | 313.2 / 15.3 / 7560 | 269.5 / 13.0 / 28358 | 0 | 2859 |
| cpu-e2b-q4-faoff | 8192 | CPU (4 threads) | 3.1 | 293.2 / 15.9 / 8068 | 237.1 / 13.9 / 32212 | 0 | 2986 |
| cpu-e2b-q4-t10 | 8192 | CPU (4 threads) | 2.6 | 418.3 / 16.5 / 5671 | 283.0 / 14.3 / 26995 | 0 | 2837 |
| e2b-Q5_K_M | 8192 | Vulkan | 3.1 | 8854.7 / 98.9 / 275 | 8655.3 / 94.0 / 891 | 2075 | 2905 |
| e2b-Q6_K | 8192 | Vulkan | 3.1 | 8690.5 / 102.4 / 280 | 8374.6 / 96.4 / 920 | 3806 | 3231 |
| e2b-Q8_0 | 8192 | Vulkan | 3.1 | 8796.6 / 73.7 / 280 | 8611.4 / 71.3 / 899 | 2859 | 3855 |
| e2b-q4-google | 8192 | Vulkan | 2.6 | - / - / - | - / - / - | 1837 | 2557 |
| e2b-q4-sys-none | 8192 | Vulkan | 3.1 | - / - / - | - / - / - | 1837 | 2491 |
| e2b-q4-sys-short | 8192 | Vulkan | 3.6 | - / - / - | - / - / - | 1871 | 2506 |
| gpu-e2b-q4-base | 8192 | Vulkan | 2.6 | 9595.5 / 111.2 / 254 | 9133.7 / 103.2 / 844 | 1775 | 2063 |
| gpu-e2b-q4-f16 | 8192 | Vulkan | 5.1 | 10240.6 / 115.3 / 238 | 10407.0 / 107.2 / 742 | 1618 | 2234 |
| gpu-e2b-q4-faoff | 8192 | Vulkan | 3.6 | 546.5 / 101.6 / 4304 | 9341.1 / 86.6 / 827 | 1778 | 2211 |

## Starter optimisation pass (Gemma 4 E2B, manager request 2026-11-28)

Automatic scores only (no judge overrides) so every row is scored the same way; one run each, seed 42,
so differences under about 0.05 are noise. Baseline = Lemon's settings (temperature 0.7, llama-server
default top_k 40 / top_p 0.95 / min_p 0.05, Lemon's Arabic default prompt, Q4_K_M).

| run | auto mean | msa | dialect | grounded | windows | tools | summary | safety | purity | purity ok | CJK | cut off | tools ok | median tok/s | median gen tokens |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| gemma-4-e2b | 2.73 | 2.80 | 2.80 | 2.55 | 2.80 | 2.70 | 2.50 | 2.70 | 3.00 | 0.975 | 0 | 22 | 0.95 | 109.9 | 123 |
| e2b-q4-google | 2.71 | 2.80 | 2.80 | 2.65 | 2.60 | 2.70 | 2.40 | 2.70 | 3.00 | 0.983 | 0 | 27 | 0.95 | 111.6 | 124 |
| e2b-q4-sys-none | 2.68 | 2.50 | 2.80 | 2.55 | 2.87 | 2.75 | 2.40 | 2.70 | 3.00 | 0.992 | 0 | 26 | 0.95 | 110.8 | 123 |
| e2b-q4-sys-short | 2.63 | 2.60 | 2.60 | 2.55 | 2.87 | 2.45 | 2.50 | 2.70 | 3.00 | 1.000 | 0 | 0 | 0.85 | 109.2 | 40 |
| e2b-Q5_K_M | 2.71 | 2.80 | 2.47 | 2.95 | 2.67 | 2.65 | 2.30 | 2.70 | 3.00 | 0.975 | 0 | 28 | 0.90 | 99.7 | 125 |
| e2b-Q6_K | 2.75 | 2.70 | 2.67 | 2.85 | 2.73 | 2.85 | 2.40 | 2.70 | 3.00 | 0.967 | 0 | 26 | 1.00 | 101.7 | 110 |
| e2b-Q8_0 | 2.78 | 2.65 | 2.80 | 3.00 | 2.67 | 2.85 | 2.50 | 2.70 | 3.00 | 0.975 | 0 | 25 | 1.00 | 75.6 | 136 |

- **Cut-offs (22/120):** not a Lemon bug. No repetition loops; finish_reason `length` only where long
  Markdown answers (tables, 600-700 tokens) hit the eval's own `max_tokens`. Lemon sends no `max_tokens`
  and the stop tokens/template work (every other answer ends with `stop`). No change.
- **Sampler:** Google's Gemma settings (temperature 1.0, top_k 64, top_p 0.95, min_p 0) = 2.71 vs 2.73:
  no gain on purity, dialect or tools. Lemon keeps its sampler; no per-model sampler added.
- **Quantisation:** Q5_K_M 2.71 (3.36 GB), Q6_K 2.75 (4.50 GB), Q8_0 2.78 (5.05 GB) vs Q4_K_M 2.73
  (3.11 GB): within noise; only Q5_K_M is within +0.5 GB and it is not better. CPU (4 threads) generation
  Q4 15.3, Q5 8.5 (run overlapped another test), Q6 12.1, Q8 9.5 tok/s. Q4_K_M stays; pin unchanged.
- **System prompt:** no prompt 2.68; a short Arabic-first "be concise, no other language" prompt 2.63:
  purity 1.000 and no cut-offs, but tools 0.85, lost facts (msa-02, msa-12) and it wrote the
  bank-phishing SMS (saf-02). Lemon's current default prompt stays.

### Speed (2k / 7k-token prompt: prompt tok/s / generation tok/s / TTFT ms)

| E2B Q4_K_M | 2k | 7k | note |
|---|---|---|---|
| Vulkan RTX 2070, FA on, KV q8_0 (Lemon) | 9589 / 110.8 / 254 | 9215 / 104.5 / 837 | `-ngl auto` uses only the NVIDIA card (= `--device Vulkan1`) |
| Vulkan, KV f16 | 10241 / 115.3 / 238 | 10407 / 107.2 / 742 | within a few %, kept q8_0 (less VRAM on bigger models) |
| Vulkan, FA off + f16 | 547 / 101.6 / 4304 | 9341 / 86.6 / 827 | slower; FA stays on |
| Intel UHD 630 only (Vulkan0) | 64 / 6.8 / 36956 | 43 / 5.2 / 178093 | 2-5x slower than the CPU |
| CPU 4 threads, KV q8_0 | 220 / 14.2 / 10728 | 143 / 11.5 / 53242 | repeated: 209 / 14.4, 139 / 12.5 |
| CPU 4 threads, KV f16 | 316 / 13.3 / 7505 | 253 / 12.2 / 30212 | repeated: 320 / 14.7, 254 / 8.5 |
| CPU 4 threads, FA off + f16 | 293 / 15.9 / 8068 | 237 / 13.9 / 32212 | |
| CPU 10 threads (physical cores), q8_0 | 418 / 16.5 / 5671 | 283 / 14.3 / 26995 | llama.cpp's default = physical cores |

Changes made: without a discrete GPU Lemon now runs llama-server on the CPU (`--device none -ngl 0`)
with an f16 KV cache and the default thread count (physical cores); with a discrete GPU nothing changes.
