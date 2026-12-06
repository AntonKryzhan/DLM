#include <errno.h>
#include <fcntl.h>
#include <sys/stat.h>
#if defined(_WIN32)
#include <io.h>
#include <shellapi.h>
#include <wchar.h>
#else
#include <dlfcn.h>
#include <dirent.h>
#include <unistd.h>
#endif

void *dlm_os_system_library_open(const uint8_t *name, size_t count) {
    if (!name || !count || count > 255) return NULL;
    for (size_t i = 0; i < count; ++i) {
        uint8_t ch = name[i];
        if (!((ch >= 'A' && ch <= 'Z') || (ch >= 'a' && ch <= 'z') ||
              (ch >= '0' && ch <= '9') || ch == '.' || ch == '_' || ch == '-')) return NULL;
    }
#if defined(_WIN32)
    if (name[count - 1] == '.') return NULL;
    wchar_t file[256];
    for (size_t i = 0; i < count; ++i) file[i] = (wchar_t)name[i];
    file[count] = 0;
    return LoadLibraryExW(file, NULL, LOAD_LIBRARY_SEARCH_SYSTEM32);
#else
    char file[256];
    memcpy(file, name, count);
    file[count] = 0;
    return dlopen(file, RTLD_NOW | RTLD_LOCAL);
#endif
}

dn_raw_fn_ptr dlm_os_library_procedure(void *library, const uint8_t *name, size_t count) {
    if (!library || !name || !count || count > 255 || memchr(name, 0, count)) return NULL;
    char symbol[256];
    memcpy(symbol, name, count);
    symbol[count] = 0;
#if defined(_WIN32)
    return (dn_raw_fn_ptr)GetProcAddress((HMODULE)library, symbol);
#else
    return (dn_raw_fn_ptr)dlsym(library, symbol);
#endif
}

void dlm_os_library_close(void *library) {
    if (!library) return;
#if defined(_WIN32)
    FreeLibrary((HMODULE)library);
#else
    dlclose(library);
#endif
}

static int dno_argc;
#if defined(_WIN32)
static wchar_t **dno_argv;
#else
static char **dno_argv;
#endif

static void dno_process_begin(int argc, char **argv) {
#if defined(_WIN32)
    (void)argc;
    (void)argv;
    dno_argv=CommandLineToArgvW(GetCommandLineW(),&dno_argc);
    if (!dno_argv) dn_fail("cannot read Windows process arguments");
#else
    dno_argc=argc;
    dno_argv=argv;
#endif
}

static void dno_process_end(void) {
#if defined(_WIN32)
    if (dno_argv) LocalFree(dno_argv);
#endif
    dno_argv=NULL;
    dno_argc=0;
}

size_t dlm_os_argc(void) { return dno_argc>0?(size_t)dno_argc-1:0; }

size_t dlm_os_arg(size_t index, uint8_t *output, size_t capacity) {
    if (index>=dlm_os_argc()) return 0;
#if defined(_WIN32)
    const wchar_t *arg=dno_argv[index+1];
    size_t units=wcslen(arg);
    if (!units || units>INT_MAX) return 0;
    int count=WideCharToMultiByte(CP_UTF8,WC_ERR_INVALID_CHARS,arg,(int)units,NULL,0,NULL,NULL);
    if (count<=0) return 0;
    if (output && (size_t)count<=capacity &&
        !WideCharToMultiByte(CP_UTF8,WC_ERR_INVALID_CHARS,arg,(int)units,(char*)output,count,NULL,NULL)) return 0;
#else
    const char *arg=dno_argv[index+1];
    size_t count=strlen(arg);
    if (output && count<=capacity) memcpy(output,arg,count);
#endif
    return (size_t)count;
}

uint64_t dlm_os_monotonic_ns(void) {
#if defined(_WIN32)
    LARGE_INTEGER ticks, rate;
    if (!QueryPerformanceFrequency(&rate) || !QueryPerformanceCounter(&ticks) || ticks.QuadPart<0 || rate.QuadPart<=0) return 0;
    uint64_t value=(uint64_t)ticks.QuadPart, divisor=(uint64_t)rate.QuadPart;
    uint64_t seconds=value/divisor;
    if (seconds>UINT64_MAX/UINT64_C(1000000000)) return UINT64_MAX;
    uint64_t remainder=(uint64_t)((long double)(value%divisor)*1000000000.0L/(long double)divisor);
    uint64_t ns=seconds*UINT64_C(1000000000);
    return remainder>UINT64_MAX-ns?UINT64_MAX:ns+remainder;
#else
    struct timespec time;
    if (clock_gettime(CLOCK_MONOTONIC,&time)!=0 || time.tv_sec<0) return 0;
    uint64_t seconds=(uint64_t)time.tv_sec;
    if (seconds>UINT64_MAX/UINT64_C(1000000000)) return UINT64_MAX;
    uint64_t ns=seconds*UINT64_C(1000000000);
    return (uint64_t)time.tv_nsec>UINT64_MAX-ns?UINT64_MAX:ns+(uint64_t)time.tv_nsec;
#endif
}

int32_t dlm_os_write_console(uint8_t *bytes, size_t count, bool standard_error) {
    FILE *stream=standard_error?stderr:stdout;
    if (!count) return 0;
    return fwrite(bytes,1,count,stream)==count && fflush(stream)==0?0:EIO;
}

#if defined(_WIN32)
typedef wchar_t dno_path_unit;
#else
typedef char dno_path_unit;
#endif

static dno_path_unit *dno_path(const uint8_t *bytes, size_t count, size_t extra) {
    if (!count || count>INT_MAX || memchr(bytes,0,count)) { errno=EINVAL; return NULL; }
#if defined(_WIN32)
    int units=MultiByteToWideChar(CP_UTF8,MB_ERR_INVALID_CHARS,(const char*)bytes,(int)count,NULL,0);
    if (!units) { errno=EINVAL; return NULL; }
    wchar_t *path=malloc(((size_t)units+1+extra)*sizeof *path);
    if (!path) { errno=ENOMEM; return NULL; }
    if (!MultiByteToWideChar(CP_UTF8,MB_ERR_INVALID_CHARS,(const char*)bytes,(int)count,path,units)) {
        free(path);
        errno=EINVAL;
        return NULL;
    }
    path[units]=0;
#else
    char *path=malloc(count+1+extra);
    if (!path) { errno=ENOMEM; return NULL; }
    memcpy(path,bytes,count);
    path[count]=0;
#endif
    return path;
}

static int32_t dno_io_error(void) { return errno?(int32_t)errno:EIO; }

static void dno_finish_reader(void *raw) {
    FILE **stream=raw;
    if (*stream) { fclose(*stream); *stream=NULL; }
}

void *dlm_os_read_open(uint8_t *path_bytes, size_t count, int32_t *status) {
    FILE **reader=dn_allocate(sizeof *reader);
    ((dn_mem*)reader-1)->finalize=dno_finish_reader;
    dno_path_unit *path=dno_path(path_bytes,count,0);
    if (path) {
#if defined(_WIN32)
        *reader=_wfopen(path,L"rb");
#else
        *reader=fopen(path,"rb");
#endif
    }
    *status=*reader?0:dno_io_error();
    free(path);
    if (!*reader) { dn_deallocate(reader); return NULL; }
    return reader;
}

int32_t dlm_os_read(void *reader, uint8_t *data, size_t capacity, size_t *written) {
    FILE *file=*(FILE**)reader;
    *written=capacity?fread(data,1,capacity,file):0;
    return ferror(file)?EIO:0;
}

int32_t dlm_os_read_size(void *reader, uint64_t *size) {
#if defined(_WIN32)
    struct _stat64 info;
    if (_fstat64(_fileno(*(FILE**)reader),&info)!=0) return dno_io_error();
    if (!(info.st_mode&_S_IFREG)) return EINVAL;
#else
    struct stat info;
    if (fstat(fileno(*(FILE**)reader),&info)!=0) return dno_io_error();
    if (!S_ISREG(info.st_mode)) return EINVAL;
#endif
    if (info.st_size<0) return EINVAL;
    *size=(uint64_t)info.st_size;
    return 0;
}

int32_t dlm_os_read_seek(void *reader, uint64_t offset) {
    if (offset>INT64_MAX) return EOVERFLOW;
#if defined(_WIN32)
    return _fseeki64(*(FILE**)reader,(int64_t)offset,SEEK_SET)==0?0:dno_io_error();
#else
    off_t position=(off_t)offset;
    if (position<0 || (uint64_t)position!=offset) return EOVERFLOW;
    return fseeko(*(FILE**)reader,position,SEEK_SET)==0?0:dno_io_error();
#endif
}

void dlm_os_read_close(void *reader) {
    if (!reader) return;
    dno_finish_reader(reader);
    dn_deallocate(reader);
}

typedef struct {
    FILE *stream;
    dno_path_unit *path;
    dno_path_unit *stage;
    bool staged;
    int32_t failure;
} dno_writer;

static void dno_finish_writer(void *raw) {
    dno_writer *writer=raw;
    if (writer->stream) fclose(writer->stream);
    if (writer->staged) {
#if defined(_WIN32)
        DeleteFileW(writer->stage);
#else
        unlink(writer->stage);
#endif
    }
    free(writer->stage);
    free(writer->path);
}

void *dlm_os_writer_open(uint8_t *path_bytes, size_t path_len, int32_t *status) {
    dno_writer *writer=dn_allocate(sizeof *writer);
    ((dn_mem*)writer-1)->finalize=dno_finish_writer;
    writer->path=dno_path(path_bytes,path_len,0);
    if (!writer->path) goto failed;
    writer->stage=dno_path(path_bytes,path_len,64);
    if (!writer->stage) goto failed;
    dno_path_unit *stage=writer->stage;
    int fd=-1;
#if defined(_WIN32)
    static _Atomic uint64_t sequence;
    const size_t path_units=wcslen(stage);
    for (unsigned attempt=0;attempt<128;attempt++) {
        uint64_t serial=atomic_fetch_add_explicit(&sequence,1,memory_order_relaxed);
        if (swprintf(stage+path_units,64,L".tmp-%lu-%llu",(unsigned long)GetCurrentProcessId(),(unsigned long long)serial)<0) {
            errno=EINVAL;
            break;
        }
        fd=_wopen(stage,_O_CREAT|_O_EXCL|_O_WRONLY|_O_BINARY|_O_NOINHERIT,_S_IREAD|_S_IWRITE);
        if (fd>=0 || errno!=EEXIST) break;
    }
#else
    memcpy(stage+strlen(stage),".tmp.XXXXXX",12);
    fd=mkstemp(stage);
#endif
    if (fd<0) goto failed;
    writer->staged=true;
#if defined(_WIN32)
    writer->stream=_fdopen(fd,"wb");
#else
    writer->stream=fdopen(fd,"wb");
#endif
    if (!writer->stream) {
        int error=errno;
#if defined(_WIN32)
        _close(fd);
#else
        close(fd);
#endif
        errno=error;
        goto failed;
    }
    *status=0;
    return writer;

failed:
    *status=dno_io_error();
    dno_finish_writer(writer);
    dn_deallocate(writer);
    return NULL;
}

int32_t dlm_os_writer_write(void *raw, uint8_t *data, size_t count) {
    dno_writer *writer=raw;
    if (!writer->stream) return EINVAL;
    if (!writer->failure && count && fwrite(data,1,count,writer->stream)!=count) writer->failure=dno_io_error();
    return writer->failure;
}

int32_t dlm_os_writer_commit(void *raw) {
    dno_writer *writer=raw;
    FILE *stream=writer->stream;
    if (!stream) return EINVAL;
    int32_t result=writer->failure;
    if (!result && fflush(stream)!=0) result=dno_io_error();
#if defined(_WIN32)
    if (!result && _commit(_fileno(stream))!=0) result=dno_io_error();
#else
    if (!result && fsync(fileno(stream))!=0) result=dno_io_error();
#endif
    if (fclose(stream)!=0 && !result) result=dno_io_error();
    writer->stream=NULL;
#if defined(_WIN32)
    if (!result && !MoveFileExW(writer->stage,writer->path,MOVEFILE_REPLACE_EXISTING|MOVEFILE_WRITE_THROUGH)) result=EIO;
#else
    if (!result && rename(writer->stage,writer->path)!=0) result=dno_io_error();
#endif
    if (!result) writer->staged=false;
    return result;
}

void dlm_os_writer_close(void *writer) {
    if (!writer) return;
    dno_finish_writer(writer);
    dn_deallocate(writer);
}

int32_t dlm_os_write_atomic(uint8_t *path_bytes, size_t path_len, uint8_t *data, size_t count) {
    int32_t result;
    void *writer=dlm_os_writer_open(path_bytes,path_len,&result);
    if (!writer) return result;
    result=dlm_os_writer_write(writer,data,count);
    if (!result) result=dlm_os_writer_commit(writer);
    dlm_os_writer_close(writer);
    return result;
}

bool dlm_os_path_separator(uint8_t byte) {
#if defined(_WIN32)
    return byte=='/' || byte=='\\';
#else
    return byte=='/';
#endif
}

static bool dno_path_separator(dno_path_unit unit) {
#if defined(_WIN32)
    return unit==L'/' || unit==L'\\';
#else
    return unit=='/';
#endif
}

static int32_t dno_create_directory(dno_path_unit *path) {
#if defined(_WIN32)
    if (CreateDirectoryW(path,NULL)) return 0;
    DWORD error=GetLastError(), kind=GetFileAttributesW(path);
    if (kind!=INVALID_FILE_ATTRIBUTES) return kind&FILE_ATTRIBUTE_DIRECTORY?0:ENOTDIR;
    if (error==ERROR_ACCESS_DENIED) return EACCES;
    if (error==ERROR_INVALID_NAME) return EINVAL;
    return EIO;
#else
    if (mkdir(path,0777)==0) return 0;
    if (errno!=EEXIST) return dno_io_error();
    struct stat info;
    if (stat(path,&info)!=0) return dno_io_error();
    return S_ISDIR(info.st_mode)?0:ENOTDIR;
#endif
}

int32_t dlm_os_mkdirs(uint8_t *bytes, size_t count) {
    dno_path_unit *path=dno_path(bytes,count,0);
    if (!path) return dno_io_error();
    dno_path_unit *part=path;
#if defined(_WIN32)
    if (part[0] && part[1]==L':') part+=2;
    else if (dno_path_separator(part[0]) && dno_path_separator(part[1])) {
        part+=2;
        for (int i=0;i<2;i++) {
            while (*part && !dno_path_separator(*part)) ++part;
            while (dno_path_separator(*part)) ++part;
        }
    }
#endif
    while (dno_path_separator(*part)) ++part;
    int32_t result=0;
    while (*part) {
        while (*part && !dno_path_separator(*part)) ++part;
        dno_path_unit end=*part;
        *part=0;
        result=dno_create_directory(path);
        *part=end;
        if (result) break;
        while (dno_path_separator(*part)) ++part;
    }
    free(path);
    return result;
}

typedef struct {
#if defined(_WIN32)
    HANDLE search;
    WIN32_FIND_DATAW entry;
    bool pending;
#else
    DIR *search;
#endif
} dno_directory;

static void dno_finish_directory(void *raw) {
    dno_directory *directory=raw;
#if defined(_WIN32)
    if (directory->search!=INVALID_HANDLE_VALUE) FindClose(directory->search);
#else
    if (directory->search) closedir(directory->search);
#endif
}

void *dlm_os_directory_open(uint8_t *bytes, size_t count, int32_t *status) {
    dno_directory *directory=dn_allocate(sizeof *directory);
    ((dn_mem*)directory-1)->finalize=dno_finish_directory;
    dno_path_unit *path=dno_path(bytes,count,3);
    *status=path?0:dno_io_error();
#if defined(_WIN32)
    directory->search=INVALID_HANDLE_VALUE;
    if (path) {
        DWORD kind=GetFileAttributesW(path);
        if (kind==INVALID_FILE_ATTRIBUTES) *status=ENOENT;
        else if (!(kind&FILE_ATTRIBUTE_DIRECTORY)) *status=ENOTDIR;
        else {
            size_t units=wcslen(path);
            if (!dno_path_separator(path[units-1])) path[units++]=L'\\';
            path[units++]=L'*';
            path[units]=0;
            directory->search=FindFirstFileW(path,&directory->entry);
            directory->pending=directory->search!=INVALID_HANDLE_VALUE;
            if (!directory->pending && GetLastError()!=ERROR_FILE_NOT_FOUND) *status=EIO;
        }
    }
#else
    if (path) {
        directory->search=opendir(path);
        if (!directory->search) *status=dno_io_error();
    }
#endif
    free(path);
    if (*status) { dn_deallocate(directory); return NULL; }
    return directory;
}

int32_t dlm_os_directory_next(void *raw, uint8_t *name, size_t cap, size_t *count, uint32_t *kind, uint64_t *size, int64_t *mtime_ns) {
    dno_directory *directory=raw;
    *count=0;
    *kind=0;
    *size=0;
    *mtime_ns=0;
    for (;;) {
#if defined(_WIN32)
        if (directory->search==INVALID_HANDLE_VALUE) return 0;
        if (!directory->pending && !FindNextFileW(directory->search,&directory->entry)) {
            return GetLastError()==ERROR_NO_MORE_FILES?0:EIO;
        }
        directory->pending=false;
        WIN32_FIND_DATAW *entry=&directory->entry;
        const wchar_t *part=entry->cFileName;
        if (!wcscmp(part,L".") || !wcscmp(part,L"..") || (entry->dwFileAttributes&(FILE_ATTRIBUTE_REPARSE_POINT|FILE_ATTRIBUTE_DEVICE))) continue;
        int units=WideCharToMultiByte(CP_UTF8,WC_ERR_INVALID_CHARS,part,(int)wcslen(part),NULL,0,NULL,NULL);
        if (!units) return EINVAL;
        if ((size_t)units>cap) return ERANGE;
        if (!WideCharToMultiByte(CP_UTF8,WC_ERR_INVALID_CHARS,part,(int)wcslen(part),(char*)name,units,NULL,NULL)) return EINVAL;
        *count=(size_t)units;
        *kind=entry->dwFileAttributes&FILE_ATTRIBUTE_DIRECTORY?2:1;
        *size=((uint64_t)entry->nFileSizeHigh<<32)|entry->nFileSizeLow;
        uint64_t ticks=((uint64_t)entry->ftLastWriteTime.dwHighDateTime<<32)|entry->ftLastWriteTime.dwLowDateTime;
        uint64_t epoch=UINT64_C(116444736000000000);
        uint64_t delta=ticks>=epoch?ticks-epoch:epoch-ticks;
        if (delta<=INT64_MAX/100) *mtime_ns=(ticks>=epoch?1:-1)*(int64_t)(delta*100);
#else
        errno=0;
        struct dirent *entry=readdir(directory->search);
        if (!entry) return errno?dno_io_error():0;
        const char *part=entry->d_name;
        if (!strcmp(part,".") || !strcmp(part,"..")) continue;
        struct stat info;
        if (fstatat(dirfd(directory->search),part,&info,AT_SYMLINK_NOFOLLOW)!=0) {
            if (errno==ENOENT) continue;
            return dno_io_error();
        }
        if (!S_ISDIR(info.st_mode) && !S_ISREG(info.st_mode)) continue;
        size_t units=strlen(part);
        if (units>cap) return ERANGE;
        memcpy(name,part,units);
        *count=units;
        *kind=S_ISDIR(info.st_mode)?2:1;
        if (info.st_size>=0) *size=(uint64_t)info.st_size;
#if defined(__APPLE__)
        struct timespec time=info.st_mtimespec;
#else
        struct timespec time=info.st_mtim;
#endif
        if (time.tv_sec>=INT64_MIN/INT64_C(1000000000) && time.tv_sec<INT64_MAX/INT64_C(1000000000))
            *mtime_ns=(int64_t)time.tv_sec*INT64_C(1000000000)+time.tv_nsec;
#endif
        return 0;
    }
}

void dlm_os_directory_close(void *directory) {
    if (!directory) return;
    dno_finish_directory(directory);
    dn_deallocate(directory);
}

size_t dlm_os_decimal_f64(double value, uint8_t *output, size_t capacity) {
    if (!isfinite(value) || capacity<2) return 0;
    char text[64];
#if defined(_WIN32)
    _locale_t locale=_create_locale(LC_NUMERIC,"C");
    if (!locale) return 0;
    int count=_snprintf_l(text,sizeof text,"%.17g",locale,value);
    _free_locale(locale);
#else
    locale_t locale=newlocale(LC_NUMERIC_MASK,"C",(locale_t)0);
    if (!locale) return 0;
    locale_t previous=uselocale(locale);
    int count=previous?snprintf(text,sizeof text,"%.17g",value):-1;
    if (previous) uselocale(previous);
    freelocale(locale);
#endif
    if (count<=0 || (size_t)count>=sizeof text) return 0;
    char *exponent=strchr(text,'e');
    if (exponent && strlen(exponent)>4 && exponent[2]=='0') {
        memmove(exponent+2,exponent+3,strlen(exponent+3)+1);
        --count;
    }
    if ((size_t)count>capacity) return 0;
    memcpy(output,text,(size_t)count);
    return (size_t)count;
}
