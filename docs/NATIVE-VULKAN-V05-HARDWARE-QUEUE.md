# Pending V05 hardware queue

V05D4 complete software CI: 46636714593 and 46636583811. Hardware
pending. V05E1 implements translated VS/PS and has dedicated compiler
and software Vulkan qualification in the compiler workflow. Hardware
must use strict profile, not the software endpoint-only profile.

Run tools/native-vulkan/qualify_v05_graphics.sh with the pinned Leonida
source checkout and previously qualified fullscreen.vert/solid.frag
directory. One build; actual RTX identity; synchronization validation;
two focused workloads only. V05A-D3 accepted hardware evidence is
unchanged. Retain all logs and module identities. Failed runs preserve
target files; successful runs remove only their own temporary target.
No title launch, no automatic package installation.
