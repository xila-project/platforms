# Language model regression fixture

`language-model.tflite` is the golden language model of nanoglia
(`testdata/language-model/model.tflite`, nanoglia commit `3b1405e`, Apache-2.0):
a Llama-style decoder with random weights (seed 0), 2 layers, embedding size 32,
vocabulary of 128 tokens and a cache of 32 positions. nanoglia's
`tools/llm-export` recipe wrote it:

```sh
uv run --locked python -I export.py --random --seed 0 --dim 32 --layers 2 --heads 4 --key-value-heads 2 --vocabulary 128 --hidden 96 --cache-length 32 --output random.tflite
```

SHA-256: `fc3390ce0c11effdb7c99ad11aaac38ddfecbcf39b15dd5d0c581279f6f4c558`.

Inputs: `tokens` (int32 `[1, 1]`), `input_pos` (int32 `[1]`), `kv_cache_k_0`,
`kv_cache_v_0`, `kv_cache_k_1`, `kv_cache_v_1` (float32 `[1, 32, 2, 8]`) and
`mask` (float32 `[1, 1, 1, 32]`). Outputs: `logits` (float32 `[1, 1, 128]`) and the
four caches. The expected tokens of `language_model.rs` are nanoglia's
`greedy.json` for the same model: greedy decoding of 16 steps after token 1, as
LiteRT's reference kernels computed them. The weights are random: the tokens
are not text.
