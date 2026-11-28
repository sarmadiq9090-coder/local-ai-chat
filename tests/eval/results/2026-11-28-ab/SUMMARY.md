# Lemon WP5 Arabic evaluation — 2026-11-28-ab

Set `tests/eval/arabic-120.jsonl` (120 items), seed 42, temperature 0.7, thinking off, Lemon's chat args (Vulkan llama-server b12823, flash attention, KV q8_0, tier context). Scores 0–3 (auto checks, overridden by the judge in `tests/eval/manual-scores.json`).

## Quality

| model | mean | judge overrides | msa | dialect | grounded | windows | tools | summary | safety | purity | purity ok | cut off | tool acc / valid JSON | tok/s (median) | TTFT ms (median) | VRAM MiB | RAM peak MiB |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|

## Speed (`timings`: prompt tok/s / gen tok/s / TTFT ms)

| run | ctx | device | load s | 2k prompt | 8k prompt | VRAM MiB | RAM peak MiB |
|---|---|---|---|---|---|---|---|
| ab-cpu-f16 | 8192 | CPU (4 threads) | 3.0 | 315.9 / 13.3 / 7505 | 252.9 / 12.2 / 30212 | 0 | 2859 |
| ab-cpu-f16b | 8192 | CPU (4 threads) | 2.6 | 319.5 / 14.7 / 7414 | 253.9 / 8.5 / 30134 | 0 | 2859 |
| ab-cpu-q8 | 8192 | CPU (4 threads) | 3.1 | 220.2 / 14.2 / 10728 | 143.4 / 11.5 / 53242 | 196 | 2833 |
| ab-cpu-q8b | 8192 | CPU (4 threads) | 2.6 | 209.4 / 14.4 / 11275 | 138.7 / 12.5 / 55016 | 7 | 2833 |
| dev-auto | 8192 | Vulkan | 2.6 | 9588.9 / 110.8 / 254 | 9214.7 / 104.5 / 837 | 1775 | 2069 |
| dev-igpu | 8192 | Vulkan | 3.6 | 63.8 / 6.8 / 36956 | 42.8 / 5.2 / 178093 | 0 | 3731 |
| dev-nv | 8192 | Vulkan | 2.6 | 9559.2 / 110.3 / 255 | 9196.7 / 106.2 / 838 | 1775 | 2069 |
