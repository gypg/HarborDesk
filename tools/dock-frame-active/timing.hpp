#pragma once
#include <array>
#include <cstdint>
#include <string>
#include <vector>

namespace frame_timing {
struct Callback {
    uint64_t sequence=0;
    int64_t entry=0,signalBegin=0,exit=0;
    DWORD threadId=0;
    bool signalled=false;
    std::string json() const {
        return "\"kind\":\"frame_arrived\",\"sequence\":"+std::to_string(sequence)
            +",\"entry_qpc\":"+std::to_string(entry)+",\"signal_begin_qpc\":"+std::to_string(signalBegin)
            +",\"exit_qpc\":"+std::to_string(exit)+",\"thread_id\":"+std::to_string(threadId)
            +",\"signal_ok\":"+(signalled?"true":"false");
    }
};
struct Snapshot {
    uint64_t sequence=0;
    int64_t entry=0,exit=0;
    std::string json() const {
        return "{\"sequence\":"+std::to_string(sequence)+",\"entry_qpc\":"+std::to_string(entry)
            +",\"exit_qpc\":"+std::to_string(exit)+"}";
    }
};
struct Crop {
    const char* label="unset";
    int64_t copyBegin=0,copyEnd=0,mapBegin=0,mapEnd=0,cpuCopyEnd=0,unmapEnd=0;
    std::string json() const {
        return "{\"label\":\""+std::string(label)+"\",\"copy_begin_qpc\":"+std::to_string(copyBegin)
            +",\"copy_end_qpc\":"+std::to_string(copyEnd)+",\"map_begin_qpc\":"+std::to_string(mapBegin)
            +",\"map_end_qpc\":"+std::to_string(mapEnd)+",\"cpu_copy_end_qpc\":"+std::to_string(cpuCopyEnd)
            +",\"unmap_end_qpc\":"+std::to_string(unmapEnd)+"}";
    }
};
struct Dwm {
    int64_t begin=0,end=0;
    HRESULT status=E_PENDING;
    DWM_TIMING_INFO info{};
    void sample() {
        info.cbSize=sizeof(info);begin=qpc();
        status=DwmGetCompositionTimingInfo(nullptr,&info);end=qpc();
    }
    std::string json() const {
        return "{\"begin_qpc\":"+std::to_string(begin)+",\"end_qpc\":"+std::to_string(end)
            +",\"hresult\":\"0x"+hex(uint32_t(status),8)+"\",\"qpc_vblank\":"+std::to_string(info.qpcVBlank)
            +",\"qpc_compose\":"+std::to_string(info.qpcCompose)
            +",\"qpc_refresh_period\":"+std::to_string(info.qpcRefreshPeriod)
            +",\"refresh_count\":"+std::to_string(info.cRefresh)+"}";
    }
};
struct Frame {
    int64_t waitBegin=0,waitEnd=0,retrieveBegin=0,retrieveEnd=0,stampBegin=0,stampEnd=0,readBegin=0,readEnd=0;
    DWORD waitResult=WAIT_FAILED;
    Snapshot before{},after{};
    std::vector<Crop> crops;
    Dwm dwm;
    std::string json() const {
        std::string result="{\"schema\":1,\"wait_begin_qpc\":"+std::to_string(waitBegin)
            +",\"wait_end_qpc\":"+std::to_string(waitEnd)+",\"wait_result\":"+std::to_string(waitResult)
            +",\"retrieve_begin_qpc\":"+std::to_string(retrieveBegin)+",\"retrieve_end_qpc\":"+std::to_string(retrieveEnd)
            +",\"stamp_begin_qpc\":"+std::to_string(stampBegin)+",\"stamp_end_qpc\":"+std::to_string(stampEnd)
            +",\"gpu_read_begin_qpc\":"+std::to_string(readBegin)+",\"gpu_read_end_qpc\":"+std::to_string(readEnd)
            +",\"latest_completed_callback_before\":"+before.json()+",\"latest_completed_callback_after\":"+after.json()
            +",\"callback_snapshot_is_frame_binding\":false,\"crops\":[";
        for(size_t i=0;i<crops.size();++i) {if(i)result+=',';result+=crops[i].json();}
        return result+"],\"dwm\":"+dwm.json()+"}";
    }
};
}
