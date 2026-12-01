# Official GDK service reference probe

This independent diagnostic program calls the public GDK APIs, not a
private COM ABI or the game's executable. It tests runtime initialization
and the device-wide connectivity query. It does not sign in, modify
account state, verify entitlements, install services, or report a
successful network connection merely because the query succeeded.

## Build on a supported developer machine

Use an official Windows GDK installation and the x64 MSVC environment.
Supply the GameKit directory from that installation:

```powershell
cmake -S tests/gdk-service-reference -B build/gdk-service-reference -A x64 -DGDK_GAMEKIT="C:/path/to/GRDK/GameKit"
cmake --build build/gdk-service-reference --config Release
```

The example path is a placeholder for your installed SDK. Deploy the
result as part of your own authorized GDK development application with
its proper developer configuration. No third-party game's package
identity, configuration, SDK binaries or replacement runtime DLLs are
required or supplied by this repository.

The program prints the runtime initialization HRESULT, connectivity
query HRESULT, and on query success the network-initialized flag and
connectivity level. A failure is an observation, not a reason to bypass
the runtime. It exits 2 on runtime initialization failure, 3 on query
failure, and 0 if the query completes. Exit 0 does not imply connectivity.

For account interoperability, use Microsoft's documented XUser sign-in
flow in an authorized test application and actual provisioned test
account. A network hint does not imply a signed-in user or entitlement.
No user acquisition is performed by this probe.

## References

- https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/networking/xnetworking/functions/xnetworkinggetconnectivityhint
- https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/networking/xnetworking/structs/xnetworkingconnectivityhint
- https://learn.microsoft.com/en-us/gaming/gdk/docs/gdk-dev/pc-dev/tutorials/get-started-with-custom-engine/gc-get-started-with-custom-engine-pc
- https://learn.microsoft.com/en-us/gaming/gdk/docs/features/common/user/player-identity-xuser

The SDK and supported runtime are not available in the portable Linux CI.
This source and build description remain SDK-build-unverified until
executed in an authorized developer environment. No private interface
compatibility or title initialization is established.
