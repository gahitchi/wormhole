# Compiler-bearing RPC deadlines

The guest previously allowed 300 seconds only for opcode 35 with compute
JIT configured. Retail compute (71), retail graphics (67, 93, 100, 102,
104, 107), and live raw graphics (123) also reach compiler-bearing host
paths. Ordinary requests retain the 30-second inactivity timeout.
Compiler-bearing requests conditionally receive a 1200-second socket
response inactivity timeout; restore the ordinary setting after success
or nonfatal rejection. Raw graphics normalization is included even
when a precompiled package is used. The existing per-job compiler
watchdogs, admission deadline, and external title observation limit
are unchanged. This is not a guarantee of total response time or
successful compilation. It prevents a known mismatch between the
transport and bounded compiler admission paths. No title execution
evidence yet.

Shared production/fixture policy is tested over all 256 opcode values
and 16 feature combinations with the native C compiler. Windows socket
behavior remains subject to PE qualification. The existing timeout
on partial ordinary frames and on the host's reads is unchanged.
