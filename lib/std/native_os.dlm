module std.native_os

native {
    trust "dlm.os.v1";
    extern "C" fn dlm_os_argc() -> USize from "dlm.os.v1" guarantees(NoUnwind);
    extern "C" fn dlm_os_arg(index: USize, output: Ptr<U8>, capacity: USize) -> USize from "dlm.os.v1" guarantees(NoUnwind);
    extern "C" fn dlm_os_monotonic_ns() -> U64 from "dlm.os.v1" guarantees(NoUnwind);
    extern "C" fn dlm_os_write_console(bytes: Ptr<U8>, count: USize, standard_error: Bool) -> I32 from "dlm.os.v1" guarantees(NoUnwind);
    extern "C" fn dlm_os_read_open(path: Ptr<U8>, count: USize, status: Ptr<I32>) -> OpaqueHandle from "dlm.os.v1" guarantees(NoUnwind,ThreadSafe);
    extern "C" fn dlm_os_read(reader: OpaqueHandle, bytes: Ptr<U8>, capacity: USize, count: Ptr<USize>) -> I32 from "dlm.os.v1" guarantees(NoUnwind,ThreadSafe);
    extern "C" fn dlm_os_read_size(reader: OpaqueHandle, size: Ptr<U64>) -> I32 from "dlm.os.v1" guarantees(NoUnwind,ThreadSafe);
    extern "C" fn dlm_os_read_seek(reader: OpaqueHandle, offset: U64) -> I32 from "dlm.os.v1" guarantees(NoUnwind,ThreadSafe);
    extern "C" fn dlm_os_read_close(reader: OpaqueHandle) -> Unit from "dlm.os.v1" guarantees(NoUnwind,ThreadSafe);
    extern "C" fn dlm_os_write_atomic(path: Ptr<U8>, path_len: USize, bytes: Ptr<U8>, count: USize) -> I32 from "dlm.os.v1" guarantees(NoUnwind);
    extern "C" fn dlm_os_writer_open(path: Ptr<U8>, count: USize, status: Ptr<I32>) -> OpaqueHandle from "dlm.os.v1" guarantees(NoUnwind);
    extern "C" fn dlm_os_writer_write(writer: OpaqueHandle, data_: Ptr<U8>, count: USize) -> I32 from "dlm.os.v1" guarantees(NoUnwind);
    extern "C" fn dlm_os_writer_commit(writer: OpaqueHandle) -> I32 from "dlm.os.v1" guarantees(NoUnwind);
    extern "C" fn dlm_os_writer_close(writer: OpaqueHandle) -> Unit from "dlm.os.v1" guarantees(NoUnwind);
    extern "C" fn dlm_os_path_separator(byte: U8) -> Bool from "dlm.os.v1" guarantees(NoUnwind,ThreadSafe);
    extern "C" fn dlm_os_mkdirs(path: Ptr<U8>, count: USize) -> I32 from "dlm.os.v1" guarantees(NoUnwind);
    extern "C" fn dlm_os_directory_open(path: Ptr<U8>, count: USize, status: Ptr<I32>) -> OpaqueHandle from "dlm.os.v1" guarantees(NoUnwind);
    extern "C" fn dlm_os_directory_next(directory: OpaqueHandle, name: Ptr<U8>, capacity: USize, count: Ptr<USize>, kind: Ptr<U32>, size: Ptr<U64>, mtime_ns: Ptr<I64>) -> I32 from "dlm.os.v1" guarantees(NoUnwind);
    extern "C" fn dlm_os_directory_close(directory: OpaqueHandle) -> Unit from "dlm.os.v1" guarantees(NoUnwind);
    extern "C" fn dlm_os_decimal_f64(value: F64, output: Ptr<U8>, capacity: USize) -> USize from "dlm.os.v1" guarantees(NoUnwind);

    record OsRead repr(C) { bytes: Buffer<U8>; status: I32; }
    record OsReader repr(C) { inner: Resource<OpaqueHandle,os_reader_close>; status: I32; }
    record OsReadStep repr(C) { count: USize; status: I32; }
    record OsFileSize repr(C) { bytes: U64; status: I32; }
    record OsWriter repr(C) { inner: Resource<OpaqueHandle,os_writer_close>; status: I32; }
    record OsDirectory repr(C) { inner: Resource<OpaqueHandle,os_directory_close>; status: I32; }
    record OsDirectoryEntry repr(C) { count: USize; kind: U32; bytes: U64; modified_ns: I64; status: I32; }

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
    unsafe fn os_writer_close(writer: &mut OpaqueHandle) -> Unit guarantees(NoUnwind) { dlm_os_writer_close(*writer); }
    unsafe fn os_directory_close(directory: &mut OpaqueHandle) -> Unit guarantees(NoUnwind) { dlm_os_directory_close(*directory); }

    fn os_open_reader(path: Slice<U8>) -> OsReader {
        let mut status: I32 = 0;
        unsafe {
            let handle_: OpaqueHandle = dlm_os_read_open(data(path),len(path),as_raw(borrowed_ptr(&mut status)));
            return OsReader(resource(handle_),status);
        }
    }

    fn os_read_into(reader: &mut OsReader, bytes: &mut Buffer<U8>, start: USize, capacity: USize) -> OsReadStep {
        if reader.status != 0 { return OsReadStep(0,reader.status); }
        if start > len(bytes) || capacity > len(bytes)-start { return OsReadStep(0,-1); }
        if capacity == 0 { return OsReadStep(0,0); }
        let mut count: USize = 0;
        unsafe {
            let status: I32 = dlm_os_read(*resource_get(&reader.inner),ptr_offset(data(bytes),start),capacity,
                as_raw(borrowed_ptr(&mut count)));
            return OsReadStep(count,status);
        }
    }

    fn os_read_chunk(reader: &mut OsReader, bytes: &mut Buffer<U8>) -> OsReadStep {
        let capacity: USize = len(bytes);
        return os_read_into(reader,bytes,0,capacity);
    }

    fn os_file_read_at(path: Slice<U8>, offset: U64, bytes: &mut Buffer<U8>, start: USize,
        capacity: USize) -> OsReadStep guarantees(ThreadSafe) {
        let mut reader: OsReader = os_open_reader(path);
        if reader.status != 0 { return OsReadStep(0,reader.status); }
        if offset != 0 {
            let status: I32 = os_read_seek(&mut reader,offset);
            if status != 0 { return OsReadStep(0,status); }
        }
        return os_read_into(&mut reader,bytes,start,capacity);
    }

    fn os_file_size(path: Slice<U8>) -> OsFileSize guarantees(ThreadSafe) {
        let reader: OsReader = os_open_reader(path);
        return os_read_size(&reader);
    }

    fn os_read_size(reader: &OsReader) -> OsFileSize {
        let mut size: U64 = 0;
        if reader.status != 0 { return OsFileSize(0,reader.status); }
        unsafe {
            let status: I32 = dlm_os_read_size(*resource_get(&reader.inner),as_raw(borrowed_ptr(&mut size)));
            return OsFileSize(size,status);
        }
    }

    fn os_read_seek(reader: &mut OsReader, offset: U64) -> I32 {
        if reader.status != 0 { return reader.status; }
        unsafe { return dlm_os_read_seek(*resource_get(&reader.inner),offset); }
    }

    fn os_open_writer(path: Slice<U8>) -> OsWriter {
        let mut status: I32 = 0;
        unsafe {
            let handle_: OpaqueHandle = dlm_os_writer_open(data(path),len(path),as_raw(borrowed_ptr(&mut status)));
            return OsWriter(resource(handle_),status);
        }
    }

    fn os_write_chunk(writer: &mut OsWriter, bytes: Slice<U8>) -> I32 {
        if writer.status != 0 { return writer.status; }
        unsafe { return dlm_os_writer_write(*resource_get(&writer.inner),data(bytes),len(bytes)); }
    }

    fn os_commit_writer(writer: &mut OsWriter) -> I32 {
        if writer.status != 0 { return writer.status; }
        unsafe { return dlm_os_writer_commit(*resource_get(&writer.inner)); }
    }

    fn os_path_separator(byte: U8) -> Bool guarantees(ThreadSafe) {
        unsafe { return dlm_os_path_separator(byte); }
    }

    fn os_make_directories(path: Slice<U8>) -> I32 {
        unsafe { return dlm_os_mkdirs(data(path),len(path)); }
    }

    fn os_open_directory(path: Slice<U8>) -> OsDirectory {
        let mut status: I32 = 0;
        unsafe {
            let handle_: OpaqueHandle = dlm_os_directory_open(data(path),len(path),as_raw(borrowed_ptr(&mut status)));
            return OsDirectory(resource(handle_),status);
        }
    }

    fn os_directory_next(directory: &mut OsDirectory, name: &mut Buffer<U8>) -> OsDirectoryEntry {
        let mut result: OsDirectoryEntry = zero<OsDirectoryEntry>();
        if directory.status != 0 { result.status = directory.status; return result; }
        unsafe {
            result.status = dlm_os_directory_next(*resource_get(&directory.inner),data(name),len(name),
                as_raw(borrowed_ptr(&mut result.count)),as_raw(borrowed_ptr(&mut result.kind)),
                as_raw(borrowed_ptr(&mut result.bytes)),as_raw(borrowed_ptr(&mut result.modified_ns)));
        }
        return result;
    }

    fn os_file_read(path: Slice<U8>, limit: USize) -> OsRead guarantees(ThreadSafe) {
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
