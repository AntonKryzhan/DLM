#include <errno.h>
#include <fcntl.h>
#if defined(_WIN32)
#include <io.h>
#include <shellapi.h>
#include <sys/stat.h>
#include <wchar.h>
#else
#include <unistd.h>
#endif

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

void dlm_os_read_close(void *reader) {
    if (!reader) return;
    dno_finish_reader(reader);
    dn_deallocate(reader);
}

int32_t dlm_os_write_atomic(uint8_t *path_bytes, size_t path_len, uint8_t *data, size_t count) {
    dno_path_unit *path=dno_path(path_bytes,path_len,0);
    if (!path) return dno_io_error();
    dno_path_unit *stage=dno_path(path_bytes,path_len,64);
    if (!stage) { int32_t error=dno_io_error(); free(path); return error; }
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
    if (fd<0) { int32_t error=dno_io_error(); free(stage); free(path); return error; }
#if defined(_WIN32)
    FILE *stream=_fdopen(fd,"wb");
#else
    FILE *stream=fdopen(fd,"wb");
#endif
    int32_t result=0;
    if (!stream) {
        result=dno_io_error();
#if defined(_WIN32)
        _close(fd);
#else
        close(fd);
#endif
    } else {
        if ((count && fwrite(data,1,count,stream)!=count) || fflush(stream)!=0) result=dno_io_error();
#if defined(_WIN32)
        if (!result && _commit(fd)!=0) result=dno_io_error();
#else
        if (!result && fsync(fd)!=0) result=dno_io_error();
#endif
        if (fclose(stream)!=0 && !result) result=dno_io_error();
    }
#if defined(_WIN32)
    if (!result && !MoveFileExW(stage,path,MOVEFILE_REPLACE_EXISTING|MOVEFILE_WRITE_THROUGH)) result=EIO;
    if (result) DeleteFileW(stage);
#else
    if (!result && rename(stage,path)!=0) result=dno_io_error();
    if (result) unlink(stage);
#endif
    free(stage);
    free(path);
    return result;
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
