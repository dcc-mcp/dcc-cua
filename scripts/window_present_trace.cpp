// PID-filtered, real-time ETW timing companion for an already bound dcc-cua
// window. No injection, screen reads, hooks, global trace stop or event payload
// logging. See docs/design/window-present-timing.md for the limits of each signal.
#define NOMINMAX
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <tlhelp32.h>
#include <array>
#include <evntrace.h>
#include <evntcons.h>
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <cstdlib>
#include <string>
#include <vector>
#include <thread>
#include <algorithm>
#include <initializer_list>

namespace {
constexpr GUID Win32k{0x8c416c79,0xd49b,0x4f01,{0xa4,0x67,0xe5,0x6d,0x3a,0xa8,0x23,0x4c}};
constexpr GUID DwmCore{0x9e9bba3c,0x2e38,0x40cb,{0x99,0xf4,0x9e,0x82,0x81,0x42,0x51,0x64}};
constexpr GUID Dxgi{0xca11c036,0x0102,0x4a2d,{0xa6,0xad,0xf0,0x3c,0xfe,0xd5,0xd3,0xc9}};
constexpr GUID D3D9{0x783aca0a,0x790e,0x4d7f,{0x84,0x51,0xaa,0x85,0x05,0x11,0xc6,0xb9}};
constexpr GUID Dxg{0x802ec45a,0x1e99,0x4b83,{0x99,0x20,0x87,0xc9,0x82,0x77,0xba,0x9d}};
struct Row {
    int64_t qpc;
    ULONG tid;
    const char* source;
    USHORT id;
    bool exact;
    int width, height;
    int x=0, y=0;
    unsigned path=0,depth=0;
};

struct Trace {
    ULONG pid;
    uint64_t hwnd;
    std::vector<Row> rows;
    unsigned dropped = 0;
    ULONG compositor = 0;
    uint64_t base=0,limit=0;
    std::array<uint64_t,128> paths{};
    unsigned count=0;
};

// Aggregate ETW host call paths into run-local ordinal IDs. No saved
// addresses, symbols, window contents or events for other windows.
void classify_path(Trace& trace, const EVENT_RECORD& e, Row& row) noexcept {
    if(!trace.base) return;
    for(USHORT n=0;n<e.ExtendedDataCount;++n) {
        const auto& item=e.ExtendedData[n];
        if(item.ExtType!=EVENT_HEADER_EXT_TYPE_STACK_TRACE64 || item.DataSize<16 || !item.DataPtr) continue;
        const auto* bytes=reinterpret_cast<const BYTE*>(item.DataPtr);
        uint64_t sig=14695981039346656037ULL;
        for(unsigned pos=8;pos+8<=item.DataSize && row.depth<12;pos+=8){
            uint64_t address=0;
            std::memcpy(&address,bytes+pos,8);
            if(address>=trace.base && address<trace.limit) {
                sig=(sig^(address-trace.base))*1099511628211ULL;
                ++row.depth;
            }
        }
        if(row.depth==0) continue;
        for(unsigned i=0;i<trace.count;++i) {
            if(trace.paths[i]==sig){row.path=i+1;return;}
        }
        if(trace.count<trace.paths.size()) {
            trace.paths[trace.count++]=sig;
            row.path=trace.count;
        }
        return;
    }
}

void bind_image(Trace& trace) {
    HANDLE snapshot=CreateToolhelp32Snapshot(TH32CS_SNAPMODULE,trace.pid);
    if(snapshot==INVALID_HANDLE_VALUE) return;
    MODULEENTRY32W module{};
    module.dwSize=sizeof(module);
    if(Module32FirstW(snapshot,&module)) {
        trace.base=reinterpret_cast<uintptr_t>(module.modBaseAddr);
        trace.limit=trace.base+module.modBaseSize;
    }
    CloseHandle(snapshot);
}

template<class T> T field(const EVENT_RECORD& event, size_t offset) noexcept {
    T value{};
    if (event.UserData && offset+sizeof(T)<=event.UserDataLength)
        std::memcpy(&value, static_cast<const BYTE*>(event.UserData)+offset, sizeof(T));
    return value;
}

void WINAPI receive(PEVENT_RECORD event) noexcept {
    auto& capture = *static_cast<Trace*>(event->UserContext);
    const auto& head = event->EventHeader;
    const bool dwm=capture.compositor && head.ProcessId==capture.compositor;
    if (head.ProcessId != capture.pid && !dwm) return;
    const auto id = head.EventDescriptor.Id;
    const auto version = head.EventDescriptor.Version;
    const auto& provider = head.ProviderId;
    const unsigned ptr = (head.Flags & EVENT_HEADER_FLAG_32_BIT_HEADER) ? 4 : 8;
    const char* source = nullptr;
    unsigned window = UINT_MAX, rect = UINT_MAX;
    // Session-wide DWM clock only. Never retain a desktop payload. No
    // association with a target surface is implied by a scheduling tick.
    if(dwm && IsEqualGUID(provider,DwmCore)) {
        if(id!=13 && id!=14 && id!=15 && id!=16 && id!=59 && id!=60 && id!=61 && id!=62) return;
        if (capture.rows.size()>=capture.rows.capacity()) {++capture.dropped;return;}
        capture.rows.push_back({head.TimeStamp.QuadPart,head.ThreadId,"DwmClock",id,false,0,0});
        return;
    }
    if(dwm && (!IsEqualGUID(provider,Win32k) || version!=0 ||
        (id!=122 && id!=120 && id!=121 && id!=117 && id!=181)))return;
    if (IsEqualGUID(provider, Win32k) && version==0) {
        switch (id) {
        case 39: case 40: window=0; rect=ptr*3; break;
        case 41: case 42: window=0; rect=ptr+8; break;
        case 117: case 120: case 121: case 181: window=0; rect=ptr; break;
        case 122: window=8; break;
        case 33: case 151: break;
        default: return;
        }
        source=dwm?"DwmWin32k":"Win32k";
    } else if (IsEqualGUID(provider,Dxg)) {
        if (id==184 && version==1) window=4;
        else if (id==166 && version==0) window=0;
        else if (id!=168 && id!=171 && id!=215) return;
        source="DxgKrnl";
    } else if (IsEqualGUID(provider,Dxgi) && (id==42 || id==43 || id==55 || id==56)) {
        source="DXGI";
    } else if (IsEqualGUID(provider,D3D9) && (id==1 || id==2)) {
        source="D3D9";
    } else return;

    if (window!=UINT_MAX) {
        const auto handle = ptr==4 ? uint64_t(field<uint32_t>(*event,window)) : field<uint64_t>(*event,window);
        if (handle!=capture.hwnd) return;
    }
    int width=0,height=0;
    if (rect!=UINT_MAX && event->UserDataLength>=rect+16) {
        const int64_t w = int64_t(field<int32_t>(*event,rect+8))-field<int32_t>(*event,rect);
        const int64_t h = int64_t(field<int32_t>(*event,rect+12))-field<int32_t>(*event,rect+4);
        if (w>0 && w<65536 && h>0 && h<65536) {width=int(w);height=int(h);}
    }
    if (capture.rows.size()>=capture.rows.capacity()) { ++capture.dropped; return; }
    Row row{head.TimeStamp.QuadPart,head.ThreadId,source,id,window!=UINT_MAX,width,height};
    if(width && height) {
        row.x=field<int32_t>(*event,rect);
        row.y=field<int32_t>(*event,rect+4);
    }
    if(!dwm && id==41 && IsEqualGUID(provider,Win32k)) classify_path(capture,*event,row);
    capture.rows.push_back(row);
}

ULONG enable(TRACEHANDLE h, const GUID& provider, ULONG pid, ULONGLONG keywords, std::initializer_list<USHORT> ids, ULONG peer=0, bool paths=false) {
    alignas(EVENT_FILTER_EVENT_ID) BYTE bytes[sizeof(EVENT_FILTER_EVENT_ID)+32*sizeof(USHORT)]{};
    auto* filter = reinterpret_cast<EVENT_FILTER_EVENT_ID*>(bytes);
    filter->FilterIn=TRUE;
    filter->Count=static_cast<USHORT>(ids.size());
    std::copy(ids.begin(),ids.end(),filter->Events);
    ULONG pids[2]{pid,peer};
    alignas(EVENT_FILTER_EVENT_ID) BYTE stack_ids[sizeof(EVENT_FILTER_EVENT_ID)]{};
    auto* stacks=reinterpret_cast<EVENT_FILTER_EVENT_ID*>(stack_ids);
    stacks->FilterIn=TRUE;stacks->Count=1;stacks->Events[0]=41;
    EVENT_FILTER_DESCRIPTOR filters[3]{
        {reinterpret_cast<ULONGLONG>(pids),static_cast<ULONG>(peer?sizeof(pids):sizeof(pid)),EVENT_FILTER_TYPE_PID},
        {reinterpret_cast<ULONGLONG>(filter),static_cast<ULONG>(offsetof(EVENT_FILTER_EVENT_ID,Events)+ids.size()*sizeof(USHORT)),EVENT_FILTER_TYPE_EVENT_ID},
        {reinterpret_cast<ULONGLONG>(stacks),static_cast<ULONG>(offsetof(EVENT_FILTER_EVENT_ID,Events)+sizeof(USHORT)),EVENT_FILTER_TYPE_STACKWALK}
    };
    ENABLE_TRACE_PARAMETERS params{};
    params.Version=ENABLE_TRACE_PARAMETERS_VERSION_2;
    params.FilterDescCount=paths?3:2;
    params.EnableProperty=paths?EVENT_ENABLE_PROPERTY_STACK_TRACE:0;
    params.EnableFilterDesc=filters;
    return EnableTraceEx2(h,&provider,EVENT_CONTROL_CODE_ENABLE_PROVIDER,TRACE_LEVEL_VERBOSE,keywords,0,1500,&params);
}

struct Session {
    EVENT_TRACE_PROPERTIES props{};
    wchar_t extra[128]{};
    TRACEHANDLE h=0;
    bool open=false;
    ULONG stop(){
        if(!open) return ERROR_SUCCESS;
        const auto status=ControlTraceW(h,nullptr,&props,EVENT_TRACE_CONTROL_STOP);
        if (status==ERROR_SUCCESS || status==ERROR_WMI_INSTANCE_NOT_FOUND) open=false;
        return status;
    }
    ~Session(){stop();}
};
} // namespace

struct Activity {
    int64_t qpc;
    uint64_t thread_cycles,thread_user,thread_kernel,process_user,process_kernel;
};

uint64_t elapsed(FILETIME t) {
    return (uint64_t(t.dwHighDateTime)<<32)|t.dwLowDateTime;
}

void sample_activity(HANDLE process, HANDLE thread, std::vector<Activity>& data) {
    LARGE_INTEGER qpc{};
    FILETIME start{},stop{},tk{},tu{},pk{},pu{};
    ULONG64 cycles=0;
    if (GetThreadTimes(thread,&start,&stop,&tk,&tu)
        && QueryThreadCycleTime(thread,&cycles)
        && GetProcessTimes(process,&start,&stop,&pk,&pu)
        && QueryPerformanceCounter(&qpc)) {
        data.push_back({qpc.QuadPart,cycles,elapsed(tu),elapsed(tk),elapsed(pu),elapsed(pk)});
    }
}

int wmain(int argc,wchar_t** argv) {
    if(argc!=8 && argc!=9) {
        std::fprintf(stderr,"Usage: window_present_trace PID HWND CREATION_FILETIME MAX_SECONDS NEW_CSV STOP_FILE WINDOW_TID [DWM_PID]\n");
        return 2;
    }
    Trace capture{};
    capture.pid=wcstoul(argv[1],nullptr,10);
    capture.hwnd=wcstoull(argv[2],nullptr,10);
    const uint64_t created=wcstoull(argv[3],nullptr,10);
    const unsigned seconds=wcstoul(argv[4],nullptr,10);
    if(!capture.pid || !capture.hwnd || !created || !seconds || seconds>180) return 2;
    HANDLE process=OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION|SYNCHRONIZE,FALSE,capture.pid);
    FILETIME creation{},end{},kernel{},user{};
    if(!process || !GetProcessTimes(process,&creation,&end,&kernel,&user) ||
        ((uint64_t(creation.dwHighDateTime)<<32)|creation.dwLowDateTime)!=created) {
        std::fprintf(stderr,"target identity mismatch\n");return 3;
    }
    const DWORD tid=wcstoul(argv[7],nullptr,10);
    HANDLE thread=OpenThread(THREAD_QUERY_LIMITED_INFORMATION|SYNCHRONIZE,FALSE,tid);
    if(!thread || GetProcessIdOfThread(thread)!=capture.pid) {
        std::fprintf(stderr,"target thread mismatch\n");return 3;
    }
    if(argc==9) {
        capture.compositor=wcstoul(argv[8],nullptr,10);
        DWORD ownerSession=0,otherSession=0;
        HANDLE compositor=OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION,FALSE,capture.compositor);
        wchar_t name[MAX_PATH]{};
        DWORD len=MAX_PATH;
        bool valid=compositor && ProcessIdToSessionId(capture.pid,&ownerSession)
            && ProcessIdToSessionId(capture.compositor,&otherSession) && ownerSession==otherSession
            && QueryFullProcessImageNameW(compositor,0,name,&len)
            && len>=8 && !_wcsicmp(name+len-8,L"\\dwm.exe");
        if(compositor) CloseHandle(compositor);
        if(!valid){std::fprintf(stderr,"compositor mismatch\n");return 3;}
        bind_image(capture);
    }
    std::vector<Activity> activity;
    activity.reserve(seconds*100+1);
    LARGE_INTEGER frequency{};
    if(!QueryPerformanceFrequency(&frequency) || frequency.QuadPart<=0) return 4;
    capture.rows.reserve(262144);
    std::wstring name=L"DccCuaPresent-"+std::to_wstring(GetCurrentProcessId())+L"-"+std::to_wstring(GetTickCount64());
    Session session;
    auto& props=session.props;
    props.Wnode.BufferSize=sizeof(EVENT_TRACE_PROPERTIES)+sizeof(session.extra);
    props.Wnode.Flags=WNODE_FLAG_TRACED_GUID;
    props.Wnode.ClientContext=1; // performance counter
    props.LogFileMode=EVENT_TRACE_REAL_TIME_MODE;
    props.LoggerNameOffset=sizeof(EVENT_TRACE_PROPERTIES);
    props.BufferSize=64;
    props.MinimumBuffers=8;
    props.MaximumBuffers=128;
    props.FlushTimer=1;
    ULONG err=StartTraceW(&session.h,name.c_str(),&props);
    if(err){std::fprintf(stderr,"StartTrace %lu\n",err);return 5;}
    session.open=true;
    EVENT_TRACE_LOGFILEW log{};
    log.LoggerName=name.data();
    log.ProcessTraceMode=PROCESS_TRACE_MODE_REAL_TIME|PROCESS_TRACE_MODE_EVENT_RECORD|PROCESS_TRACE_MODE_RAW_TIMESTAMP;
    log.Context=&capture;
    log.EventRecordCallback=receive;
    auto reader=OpenTraceW(&log);
    if(reader==INVALID_PROCESSTRACE_HANDLE){std::fprintf(stderr,"OpenTrace %lu\n",GetLastError());return 6;}
    const auto ids={USHORT(33),USHORT(39),USHORT(40),USHORT(41),USHORT(42),USHORT(117),USHORT(120),USHORT(121),USHORT(122),USHORT(151),USHORT(181)};
    auto wk=enable(session.h,Win32k,capture.pid,0x101000,ids,capture.compositor,capture.base!=0);
    if(wk && capture.base) {
        std::printf("stack provider unavailable %lu\n",wk);
        wk=enable(session.h,Win32k,capture.pid,0x101000,ids,capture.compositor,false);
    }
    if(capture.compositor) {
        auto scheduling=enable(session.h,DwmCore,capture.compositor,129,{13,14,15,16,59,60,61,62});
        std::printf("DwmClock=%lu\n",scheduling);
    }
    const auto dx=enable(session.h,Dxg,capture.pid,0x8000000,{166,168,171,184,215});
    const auto gi=enable(session.h,Dxgi,capture.pid,2,{42,43,55,56});
    const auto d9=enable(session.h,D3D9,capture.pid,2,{1,2});
    std::printf("providers Win32k=%lu DxgKrnl=%lu DXGI=%lu D3D9=%lu frequency=%lld\n",wk,dx,gi,d9,frequency.QuadPart);
    if(wk && dx && gi && d9){CloseTrace(reader);return 7;}
    ULONG consumed=0;
    std::thread pump([&]{consumed=ProcessTrace(&reader,1,nullptr,nullptr);});
    LARGE_INTEGER start{},finish{};
    QueryPerformanceCounter(&start);
    std::printf("ready %lld\n",start.QuadPart);std::fflush(stdout);
    const auto deadline=GetTickCount64()+seconds*1000;
    while(GetTickCount64()<deadline && WaitForSingleObject(process,10)==WAIT_TIMEOUT &&
        WaitForSingleObject(thread,0)==WAIT_TIMEOUT && GetFileAttributesW(argv[6])==INVALID_FILE_ATTRIBUTES) {
        sample_activity(process, thread, activity);
    }
    QueryPerformanceCounter(&finish);
    auto stopped=session.stop();
    if(stopped) CloseTrace(reader);
    pump.join();
    if(!stopped) CloseTrace(reader);
    CloseHandle(process);
    CloseHandle(thread);
    std::printf("end %lld rows=%zu lost=%lu buffers_lost=%lu dropped=%u stop=%lu consume=%lu\n",
        finish.QuadPart,capture.rows.size(),props.EventsLost,props.RealTimeBuffersLost,capture.dropped,stopped,consumed);
    if(stopped || consumed) return 8;
    FILE* f=nullptr;
    if(_wfopen_s(&f,argv[5],L"wx") || !f) return 9;
    std::fprintf(f,"qpc_ticks,pid,tid,provider,event_id,hwnd,width,height,left,top,host_path,host_depth,emitter_pid\n");
    for(const auto& row:capture.rows) {
        if(row.qpc<start.QuadPart || row.qpc>finish.QuadPart)continue;
        std::fprintf(f,"%lld,%lu,%lu,%s,%u,%llu,%d,%d,%d,%d,%u,%u,%lu\n",row.qpc,capture.pid,row.tid,row.source,
            unsigned(row.id),row.exact?static_cast<unsigned long long>(capture.hwnd):0ULL,row.width,row.height,row.x,row.y,row.path,row.depth,
            std::strncmp(row.source,"Dwm",3)==0?capture.compositor:capture.pid);
    }
    if(std::fclose(f)) return 10;
    const auto activity_path=std::wstring(argv[5])+L".cpu.csv";
    if(_wfopen_s(&f,activity_path.c_str(),L"wx") || !f) return 9;
    std::fprintf(f,"qpc_ticks,thread_cycles,thread_user,thread_kernel,process_user,process_kernel\n");
    for(const auto& row:activity) {
        std::fprintf(f,"%lld,%llu,%llu,%llu,%llu,%llu\n",row.qpc,row.thread_cycles,row.thread_user,
            row.thread_kernel,row.process_user,row.process_kernel);
    }
    return std::fclose(f) ? 10 : 0;
}
