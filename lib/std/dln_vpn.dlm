module std.dln_vpn
import std.dln_gateway

native {
    trust "dlm.gateway.v1";
    record GatewayVpn repr(C) { inner: Resource<NetOpened,gateway_vpn_dispose>; }
    record GatewayVpnServer repr(C) { inner: Resource<NetOpened,gateway_vpn_server_dispose>; }
    record GatewayVpnStatistics repr(C, version=1) { outgoing: U64; incoming: U64; sent_bytes: U64; received_bytes: U64; rejected_outgoing: U64; rejected_incoming: U64; blocked_outgoing: U64; blocked_incoming: U64; pending: USize; mtu: U32; status: I32; system: I32; }
    record GatewayVpnTransportStatistics repr(C, version=1) { reconnects: U64; discarded: U64; transport: U32; connected: U32; status: I32; system: I32; }
    record GatewayVpnServerStatistics repr(C, version=1) { accepted: U64; authenticated: U64; denied: U64; active: U64; incoming: U64; outgoing: U64; dropped: U64; revoked: U64; failed: U64; policy_errors: U64; status: I32; system: I32; }
    extern "C" fn dln_gateway_vpn_open(config: Ptr<U8>, count: USize) -> NetOpened from "dlm.gateway.v1" guarantees(NoUnwind);
    extern "C" fn dln_gateway_vpn_close(handle: OpaqueHandle) -> Unit from "dlm.gateway.v1" guarantees(NoUnwind);
    extern "C" fn dln_gateway_vpn_poll(handle: OpaqueHandle, timeout_ms: U32) -> NetIo from "dlm.gateway.v1" guarantees(NoUnwind);
    extern "C" fn dln_gateway_vpn_stop(handle: OpaqueHandle) -> NetIo from "dlm.gateway.v1" guarantees(NoUnwind);
    extern "C" fn dln_gateway_vpn_statistics(handle: OpaqueHandle) -> GatewayVpnStatistics from "dlm.gateway.v1" guarantees(NoUnwind);
    extern "C" fn dln_gateway_vpn_interface(handle: OpaqueHandle, output: Ptr<U8>, capacity: USize) -> NetIo from "dlm.gateway.v1" guarantees(NoUnwind);
    extern "C" fn dln_gateway_vpn_transport(handle: OpaqueHandle) -> GatewayVpnTransportStatistics from "dlm.gateway.v1" guarantees(NoUnwind);
    extern "C" fn dln_gateway_vpn_server_open(config: Ptr<U8>, count: USize) -> NetOpened from "dlm.gateway.v1" guarantees(NoUnwind);
    extern "C" fn dln_gateway_vpn_server_close(handle: OpaqueHandle) -> Unit from "dlm.gateway.v1" guarantees(NoUnwind);
    extern "C" fn dln_gateway_vpn_server_statistics(handle: OpaqueHandle) -> GatewayVpnServerStatistics from "dlm.gateway.v1" guarantees(NoUnwind);
    extern "C" fn dln_gateway_vpn_server_address(handle: OpaqueHandle, index: USize, output: Ptr<U8>, capacity: USize) -> NetIo from "dlm.gateway.v1" guarantees(NoUnwind);
    unsafe fn gateway_vpn_dispose(state: &mut NetOpened) -> Unit guarantees(NoUnwind) { dln_gateway_vpn_close(state.handle); }
    unsafe fn gateway_vpn_server_dispose(state: &mut NetOpened) -> Unit guarantees(NoUnwind) { dln_gateway_vpn_server_close(state.handle); }
    fn gateway_vpn(config: Slice<U8>) -> GatewayVpn { unsafe { let c: NetText=net_bytes(config);return GatewayVpn(resource(dln_gateway_vpn_open(c.data,c.count))); } }
    fn gateway_vpn_error(vpn: &GatewayVpn) -> NetworkError guarantees(NoAlloc,NoBlocking,NoIO) { let state: &NetOpened=resource_get(&vpn.inner);return NetworkError(state.status,state.system,210); }
    fn gateway_vpn_close(vpn: GatewayVpn) -> Unit { resource_close(move vpn.inner); }
    fn gateway_vpn_poll(vpn: &mut GatewayVpn, timeout_ms: U32) -> NetworkTransfer { unsafe { let state: &NetOpened=resource_get(&vpn.inner);return socket_transfer(dln_gateway_vpn_poll(state.handle,timeout_ms),211); } }
    fn gateway_vpn_stop(vpn: &mut GatewayVpn) -> NetworkError { unsafe { let state: &NetOpened=resource_get(&vpn.inner);let status: NetIo=dln_gateway_vpn_stop(state.handle);return NetworkError(status.status,status.system,215); } }
    fn gateway_vpn_statistics(vpn: &GatewayVpn) -> GatewayVpnStatistics { unsafe { let state: &NetOpened=resource_get(&vpn.inner);return dln_gateway_vpn_statistics(state.handle); } }
    fn gateway_vpn_interface(vpn: &GatewayVpn, output: &mut Buffer<U8>) -> NetworkTransfer { unsafe { let state: &NetOpened=resource_get(&vpn.inner);return socket_transfer(dln_gateway_vpn_interface(state.handle,net_output(output),len(output)),212); } }
    fn gateway_vpn_transport(vpn: &GatewayVpn) -> GatewayVpnTransportStatistics { unsafe { let state: &NetOpened=resource_get(&vpn.inner);return dln_gateway_vpn_transport(state.handle); } }
    fn gateway_vpn_server(config: Slice<U8>) -> GatewayVpnServer { unsafe { let c: NetText=net_bytes(config);return GatewayVpnServer(resource(dln_gateway_vpn_server_open(c.data,c.count))); } }
    fn gateway_vpn_server_error(server: &GatewayVpnServer) -> NetworkError guarantees(NoAlloc,NoBlocking,NoIO) { let state: &NetOpened=resource_get(&server.inner);return NetworkError(state.status,state.system,213); }
    fn gateway_vpn_server_close(server: GatewayVpnServer) -> Unit { resource_close(move server.inner); }
    fn gateway_vpn_server_statistics(server: &GatewayVpnServer) -> GatewayVpnServerStatistics { unsafe { let state: &NetOpened=resource_get(&server.inner);return dln_gateway_vpn_server_statistics(state.handle); } }
    fn gateway_vpn_server_address(server: &GatewayVpnServer, index: USize, output: &mut Buffer<U8>) -> NetworkTransfer { unsafe { let state: &NetOpened=resource_get(&server.inner);return socket_transfer(dln_gateway_vpn_server_address(state.handle,index,net_output(output),len(output)),214); } }
}
