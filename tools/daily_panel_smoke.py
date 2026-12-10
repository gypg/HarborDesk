"""Open weather through the real Dock menu on a separate, never-activated test desktop."""
import argparse,ctypes as c,json,os,tempfile
from pathlib import Path
from unittest.mock import patch
from ctypes import wintypes as w
from p1_window_smoke import U,bind,verify
from p2_actions_smoke import until,window
from p2_frame_probe import msg

def check(exe):
 menu=bind(U,'GetMenu',w.HMENU,w.HWND); sub=bind(U,'GetSubMenu',w.HMENU,w.HMENU,c.c_int); iid=bind(U,'GetMenuItemID',w.UINT,w.HMENU,c.c_int)
 def exercise(h,desk):
  panel=sub(menu(h),2);assert panel and iid(panel,0)==151 and iid(panel,1)==152
  msg(h,0x111,151);weather=until(lambda:window(desk,'HarborDesk.WeatherPanel.v2'));assert weather
  msg(weather,0x10);until(lambda:not window(desk,'HarborDesk.WeatherPanel.v2'))
  msg(h,0x111,152);center=until(lambda:window(desk,'HarborDesk.ControlCenter.v1'));assert center
  msg(center,0x10);until(lambda:not window(desk,'HarborDesk.ControlCenter.v1'))
 with tempfile.TemporaryDirectory(prefix='HarborPanelCheck-') as tmp,patch.dict(os.environ,LOCALAPPDATA=tmp):
  verify(exe.resolve(strict=True),exercise,'HarborDesk.IndependentDock.Interactive')
 print(json.dumps({'native_menu_ids':True,'weather_open_close':True,'control_center_open_close':True}))
if __name__=='__main__':
 p=argparse.ArgumentParser(description=__doc__);p.add_argument('exe',type=Path);check(p.parse_args().exe)
