/* Keep WAMR's classic interpreter and its literal pool in instruction RAM.
   This reduces flash cache contention with PSRAM. See Applications issue 425.
   These patterns match no sections when the firmware uses Wasmi. */
*(.literal.wasm_interp_call_func_bytecode)
*(.text.wasm_interp_call_func_bytecode)
