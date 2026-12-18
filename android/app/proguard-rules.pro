# Keep JNI bridge class and all native entry points intact for libp2p_vpn.so
-keep class tech.p2pvpn.MeshEngine {
    *;
}
-keepclasseswithmembernames class * {
    native <methods>;
}
-keep class tech.p2pvpn.MeshVpnService {
    *;
}
-keep class tech.p2pvpn.MeshTileService {
    *;
}
