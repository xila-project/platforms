//! A library of C symbols that the graphics library of Core needs on Windows.

// The headers of Microsoft define `vsnprintf` inline. This library gives the
// symbol to C code that declares the function itself.
#[link(name = "legacy_stdio_definitions")]
unsafe extern "C" {}
