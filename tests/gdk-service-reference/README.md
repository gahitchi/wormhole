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

## Hosted reference evidence — 2026-12-02

Run 46836484169 at 53d061912859bffac1562ed3bbceb5775801e8e6
qualified the independent x64 executable against official public PC SDK
2610.0.9661. Without an installed or app-local runtime, initialization
returned 0x89240101. With the verified Microsoft-signed app-local
runtime, initialization returned S_OK and the selected module path
matched the staged DLL. The connectivity query returned 0x8924010d
and the process exited 3. The workflow succeeded as an observation;
connectivity was not qualified. The static dependency inventory staged
only xgameruntime.dll; dynamic dependencies remain unverified.

The next comparison uses the same independent executable and vendor DLL
bytes in a separate directory with the documented default development
MicrosoftGame.config. It does not contain real or invented service
credentials, a title ID, or entitlement configuration. It records
read-only service status and any matching public SDK error declarations.
No services are installed, started or modified. The config is not a
production package or authorization artifact. The new comparison is
unverified until its own CI result is inspected; a repeated failure
must be preserved, not reinterpreted as success. The earlier successful
SDK build and app-local initialization supersede the historical
unverified status above, within the independent Windows PC scope only.
No Linux, console ABI, user, entitlement, or game compatibility claim.
