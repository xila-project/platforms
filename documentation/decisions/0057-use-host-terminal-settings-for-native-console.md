# 0057. Use host terminal settings for the native console

- Status: Superseded by 0059
- Date: 2026-12-13
- Source: [Platforms #367](https://github.com/xila-project/platforms/issues/367)
- Crate: `xila-drivers-std`

## Context

The `sudo` command reads the input terminal settings and checks that echo is
off before it prompts. The native console reported itself as a terminal but
could not supply these settings.

## Decision

On Linux and macOS, the standard input device reads and changes the host
terminal settings with `termios`. This lets the host line discipline hide
password input and handle line breaks. It also lets the shell request raw
input for command editing. The driver saves the host settings until the
caller restores the original Xila attributes. Raw input keeps the host
output processing and connection settings.

Hidden input keeps the host signal characters, except the quit character.
The native example does not handle `SIGQUIT`, so its default action would
end the process with echo off. The driver also keeps the host settings from
before its first change. Exit paths that skip the normal restore call
`restore_terminal`: the panic hook, the forced exit on a second signal, a
failed shutdown and the power device. This function only calls `tcsetattr`
on the kept settings, so signal handlers can call it.

Each standard stream reports its own terminal status. Redirected input
refuses terminal attribute requests, so it cannot receive a `sudo` prompt.

## Alternative

The terminal wrapper used on boards expects raw bytes. Using it on the host
would require changing the host terminal settings before the wrapper could
handle input.
