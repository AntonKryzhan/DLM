module std.native_library

native {
    trust "dlm.os.v1";
    extern "C" fn dlm_os_system_library_open(name: Ptr<U8>, count: USize) -> OpaqueHandle from "dlm.os.v1" guarantees(NoUnwind);
    extern "C" fn dlm_os_library_procedure(library: OpaqueHandle, name: Ptr<U8>, count: USize) -> RawFnPtr from "dlm.os.v1" guarantees(NoUnwind);
    extern "C" fn dlm_os_library_close(library: OpaqueHandle) -> Unit from "dlm.os.v1" guarantees(NoUnwind);

    record OsLibrary repr(C) { inner: Resource<OpaqueHandle,os_library_close>; }

    unsafe fn os_library_close(library: &mut OpaqueHandle) -> Unit guarantees(NoUnwind) {
        dlm_os_library_close(*library);
    }

    fn os_open_system_library(name: Slice<U8>) -> OsLibrary {
        unsafe { return OsLibrary(resource(dlm_os_system_library_open(data(name),len(name)))); }
    }

    fn os_library_is_open(library: &OsLibrary) -> Bool {
        return *resource_get(&library.inner) != handle(null<U8>());
    }

    unsafe fn os_library_procedure(library: &OsLibrary, name: Slice<U8>) -> RawFnPtr {
        return dlm_os_library_procedure(*resource_get(&library.inner),data(name),len(name));
    }
}
