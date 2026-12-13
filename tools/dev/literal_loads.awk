# Literal load filter of tools/dev/build_espressif_image.sh, run as
#   cargo ... 2>&1 | awk -f literal_loads.awk
# on the output of an Xtensa build with
# `-C llvm-args=-print-after=finalize-isel`.
#
# Espressif Rust 1.100.0.0 and Espressif clang 22.1.4 compile a byte or a half
# of the address of a static, such as `address & 0xff` or `address >> 16`, to
# an 8-bit or 16-bit load from that static, without a diagnostic
# (xila-project/platforms#432). An Xtensa literal can only be read with the
# 32-bit L32R instruction, so in the machine code after instruction selection
# every L8UI, L16UI or L16SI with the memory operand "from constant-pool" is
# this wrong code. The assembly cannot tell it from a correct read of the
# first bytes of the static, so the check reads the machine code.
#
# The filter prints the lines that are not machine code, prints each wrong
# load with its function and source location, and exits with status 1 when it
# finds one. Machine code goes to standard error of each compiler process and
# Cargo forwards it line by line, so the lines of parallel crates can
# interleave: the filter recognizes machine code by the shape of each line
# and not by the function block that it is in, so that a diagnostic in the
# middle of a block is still printed.

/^# Machine code for function / {
    name = $6
    sub(/:$/, "", name)
    functions++
    next
}

/= L(8UI|16UI|16SI) .*from constant-pool/ {
    print "Wrong literal load in " name ": " $0
    failures++
    next
}

/^(# End machine code for function |# \*\*\* IR Dump |bb\.[0-9]|Constant Pool:|Frame Objects:|Function Live Ins:|Function Live Outs:|Jump Tables:|%jump-table\.|save\/restore points:|save points |restore points |; |$)/ {
    next
}

/^  ((nnan|ninf|nsz|arcp|contract|afn|reassoc|nuw|nsw|exact|nofpexcept|unpredictable|noconvergent|disjoint|nneg|samesign|dead|renamable|early-clobber|undef|internal|killed|implicit|frame-setup|frame-destroy|debug-instr-number) )*(cp#|fi#|%|\$|[A-Z][A-Z0-9_]*( |,|$)|successors:|liveins:|predecessors:)/ {
    next
}

{
    print
    fflush()
}

END {
    if (failures) {
        print failures " wrong literal loads in " functions " functions (xila-project/platforms#432)."
        exit 1
    }
    if (functions) {
        print "Literal loads: checked the machine code of " functions " functions"
    } else {
        print "Literal loads: no machine code to check, every crate came from the build cache"
    }
}
