//! 控制中心刷新入口的可注入读取面。生产默认使用独立 WLAN/经典蓝牙通道。
use harbor_radio_panel::{model::{LoadResult, Request}, RadioWorker};

pub trait DeviceFacade {
    fn request(&self, request: Request) -> Result<(), String>;
    fn try_results(&self) -> Vec<LoadResult>;
}
impl DeviceFacade for RadioWorker {
    fn request(&self, request: Request) -> Result<(), String> {
        RadioWorker::request(self, request.page, request.generation)
    }
    fn try_results(&self) -> Vec<LoadResult> { RadioWorker::try_results(self) }
}
