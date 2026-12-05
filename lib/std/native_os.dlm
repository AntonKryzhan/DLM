module std.native_os

native {
    trust "dlm.os.v1";
    extern "C" fn dlm_os_argc() -> USize from "dlm.os.v1" guarantees(NoUnwind);
    extern "C" fn dlm_os_arg(index: USize, output: Ptr<U8>, capacity: USize) -> USize from "dlm.os.v1" guarantees(NoUnwind);
    extern "C" fn dlm_os_monotonic_ns() -> U64 from "dlm.os.v1" guarantees(NoUnwind);
    extern "C" fn dlm_os_write_console(bytes: Ptr<U8>, count: USize, standard_error: Bool) -> I32 from "dlm.os.v1" guarantees(NoUnwind);
    extern "C" fn dlm_os_read_open(path: Ptr<U8>, count: USize, status: Ptr<I32>) -> OpaqueHandle from "dlm.os.v1" guarantees(NoUnwind);
    extern "C" fn dlm_os_read(reader: OpaqueHandle, bytes: Ptr<U8>, capacity: USize, count: Ptr<USize>) -> I32 from "dlm.os.v1" guarantees(NoUnwind);
    extern "C" fn dlm_os_read_close(reader: OpaqueHandle) -> Unit from "dlm.os.v1" guarantees(NoUnwind);
    extern "C" fn dlm_os_write_atomic(path: Ptr<U8>, path_len: USize, bytes: Ptr<U8>, count: USize) -> I32 from "dlm.os.v1" guarantees(NoUnwind);
    extern "C" fn dlm_os_decimal_f64(value: F64, output: Ptr<U8>, capacity: USize) -> USize from "dlm.os.v1" guarantees(NoUnwind);

    record OsRead repr(C) { bytes: Buffer<U8>; status: I32; }

    fn os_arg_count() -> USize { unsafe { return dlm_os_argc(); } }

    fn os_arg(index: USize) -> Buffer<U8> {
        unsafe {
            let count: USize = dlm_os_arg(index, null<U8>(), 0);
            let mut bytes: Buffer<U8> = buffer<U8>(count);
            if count != 0 { assert(dlm_os_arg(index, data(&mut bytes), count) == count); }
            return move bytes;
        }
    }

    fn os_monotonic_ns() -> U64 { unsafe { return dlm_os_monotonic_ns(); } }

    fn os_console(bytes: Slice<U8>, standard_error: Bool) -> I32 {
        unsafe { return dlm_os_write_console(data(bytes), len(bytes), standard_error); }
    }

    unsafe fn os_reader_close(reader: &mut OpaqueHandle) -> Unit guarantees(NoUnwind) { dlm_os_read_close(*reader); }

    fn os_file_read(path: Slice<U8>, limit: USize) -> OsRead {
        let mut result: OsRead = zero<OsRead>();
        unsafe {
            let reader: OpaqueHandle = dlm_os_read_open(data(path), len(path), as_raw(borrowed_ptr(&mut result.status)));
            if result.status != 0 { return move result; }
            let file: Resource<OpaqueHandle,os_reader_close> = resource(reader);
            let mut used: USize = 0;
            let mut capacity: USize = 0;
            while used < limit {
                if used == capacity {
                    let mut grow: USize = capacity;
                    if grow == 0 { grow = 16384; }
                    if grow > limit - capacity { grow = limit - capacity; }
                    capacity = capacity + grow;
                    resize(&mut result.bytes, capacity);
                }
                let mut count: USize = 0;
                let handle_: OpaqueHandle = *resource_get(&file);
                let status: I32 = dlm_os_read(handle_, ptr_offset(data(&mut result.bytes), used), capacity - used,
                    as_raw(borrowed_ptr(&mut count)));
                if status != 0 { result.status = status; break; }
                used = used + count;
                if used < capacity { break; }
            }
            if result.status == 0 && used == limit {
                let mut tail: Array<U8,1> = zero<Array<U8,1>>();
                let mut count: USize = 0;
                result.status = dlm_os_read(*resource_get(&file), data(&mut tail), 1, as_raw(borrowed_ptr(&mut count)));
                if result.status == 0 && count != 0 { result.status = -1; }
            }
            if result.status != 0 { used = 0; }
            resize(&mut result.bytes, used);
        }
        return move result;
    }

    fn os_file_write_atomic(path: Slice<U8>, bytes: Slice<U8>) -> I32 {
        unsafe { return dlm_os_write_atomic(data(path), len(path), data(bytes), len(bytes)); }
    }

    fn os_append_decimal(output: &mut Buffer<U8>, value: F64) -> Bool {
        let mut buffer_: Array<U8,32> = zero<Array<U8,32>>();
        let mut count: USize = 0;
        unsafe { count = dlm_os_decimal_f64(value, data(&mut buffer_), len(&buffer_)); }
        if count == 0 || count > len(&buffer_) { return false; }
        for i in 0..count { push(output, buffer_[i]); }
        return true;
    }
}
