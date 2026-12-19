# 0065. Fuse language model attention

- Status: Accepted
- Date: 2026-12-15
- Source: [platforms#510](https://github.com/xila-project/platforms/issues/510)
- Crate: `xila-drivers-shared`
- Review trigger: a supported language model changes its inference output with fusion

## Context

Decision [0062](0062-run-language-models-with-states.md) uses persistent states
for the key and value caches of the Story Writer model. Nanoglia 0.5.2 can also
execute each attention composite as one kernel.

## Decision

Include the fused kernel in `neural-network-language-model`. Use the default
load options, which select the fused kernel for a recognized composite. Keep
the operators that nanoglia needs to expand the composite when it cannot select
the fused kernel. The classifier feature does not select the fused kernel.

## Impact on the design priorities

- On 32-bit x86 Linux, Story Writer's execution context uses 167,520 bytes
  with fusion and 263,392 bytes with separate operators. The graph block uses
  53,040 bytes with fusion and 63,072 bytes with separate operators.
- Firmware flash and static RAM measurements for both WT32 boards are in
  [platforms#510](https://github.com/xila-project/platforms/issues/510).
- The Story Writer graph runs 277 operators with fusion and 367 with
  separate operators.
- The first 32 greedy tokens match the reference output of the
  Story Writer model. All 16,384 logits in those steps match nanoglia 0.4.0
  exactly on 32-bit and 64-bit x86 Linux.
