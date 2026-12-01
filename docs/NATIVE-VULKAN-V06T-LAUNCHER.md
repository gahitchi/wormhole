# V06T — Isolated native launcher/package smoke

The explicit backend selector is a separate synthetic-only launch
tool, not a change to the reference launcher. The builder pins a clean
checkout, builds the release Linux native host and actual PE DLL with
MinGW, checks DLL imports and records SHA-256 identities. The launcher
requires the explicit native-vulkan selection and exact revision,
validates the manifest and hashes, rejects unexpected reference/fake
providers, and launches an isolated Wine prefix and authenticated native
host. Strict device selection or explicit software mode is mandatory.
The existing PE guest exercises the native Xbox copy/RTV/heap path.

CI runs the release bundle and a corrupted-artifact negative control.
The bundle does not include title data, fake XMem, game installation
changes, automatic provider replacement or fallback. This is a safe
reproducible launcher smoke, not actual title-launcher integration.
The production provider name, full imports and exact private title
launcher must be reconciled before V07. Hosted qualification pending.

```sh
python3 tools/native-vulkan/build_native_bundle.py --revision FULL_COMMIT --out NEW_BUNDLE
python3 tools/native-vulkan/launch_native_bundle.py --backend native-vulkan --bundle NEW_BUNDLE --revision FULL_COMMIT --out NEW_RECEIPT --device 10de:28e1
```
