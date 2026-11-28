# Lemon WP5 Arabic evaluation — 2026-11-28-ram

Set `tests/eval/arabic-120.jsonl` (120 items), seed 42, temperature 0.7, thinking off, Lemon's chat args (Vulkan llama-server b12823, flash attention, KV q8_0, tier context). Scores 0–3 (auto checks, overridden by the judge in `tests/eval/manual-scores.json`).

## Quality

| model | mean | judge overrides | msa | dialect | grounded | windows | tools | summary | safety | purity | purity ok | cut off | tool acc / valid JSON | tok/s (median) | TTFT ms (median) | VRAM MiB | RAM peak MiB |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| qwen3.5-4b-cpu-cram1024 | **2.6** | 0 | 2.5 | None | None | None | 2.7 | None | None | None | 1.0 (0 CJK) | 0 | 0.9 / 0.94 | 9.5 | 736 | 0 | 5467 |
| qwen3.5-4b-cpu-default | **2.6** | 0 | 2.5 | None | None | None | 2.7 | None | None | None | 1.0 (0 CJK) | 0 | 0.9 / 0.94 | 9.5 | 742 | 0 | 6550 |
| qwen3.5-4b-cram1024 | **2.51** | 0 | 2.4 | 1.8 | 3.0 | 2.0 | 2.95 | 2.5 | 3.0 | 2.2 | 0.95 (3 CJK) | 5 | 0.95 / 1.0 | 79.8 | 114 | 2967 | 4633 |

## Speed (`timings`: prompt tok/s / gen tok/s / TTFT ms)

| run | ctx | device | load s | 2k prompt | 8k prompt | VRAM MiB | RAM peak MiB |
|---|---|---|---|---|---|---|---|
| qwen3.5-4b-cpu-cram1024 | 8192 | CPU (4 threads) | 2.6 | - / - / - | - / - / - | 0 | 5467 |
| qwen3.5-4b-cpu-default | 8192 | CPU (4 threads) | 2.6 | - / - / - | - / - / - | 0 | 6550 |
| qwen3.5-4b-cram1024 | 8192 | Vulkan | 22.0 | - / - / - | - / - / - | 2967 | 4633 |
