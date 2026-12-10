"""Observe a user-initiated system tray focus/menu check. No simulated input or window titles."""
import argparse
import ctypes as c
from ctypes import wintypes as w
import json
from pathlib import Path
import sys
import time

U = c.WinDLL('user32',use_last_error=True)
def fn(name,ret,*args):
 f=getattr(U,name);f.argtypes=args;f.restype=ret;return f
class GUI(c.Structure):
 _fields_=[('cbSize',w.DWORD),('flags',w.DWORD)]+[(field,w.HWND) for field in ('active','focus','capture','menu','move','caret')]+[('rect',w.RECT)]
fg=fn('GetForegroundWindow',w.HWND);cls=fn('GetClassNameW',c.c_int,w.HWND,w.LPWSTR,c.c_int);info=fn('GetGUIThreadInfo',w.BOOL,w.DWORD,c.POINTER(GUI));parent=fn('GetParent',w.HWND,w.HWND);metric=fn('GetSystemMetrics',c.c_int,c.c_int)
def kind(h):
 buf=c.create_unicode_buffer(256)
 return buf.value if h and cls(h,buf,len(buf)) else ''
def is_tray_focus(h):
 seen=set();kinds=set()
 while h and h not in seen and len(seen)<12:
  seen.add(h);kinds.add(kind(h));h=parent(h)
 return bool(kinds&{'TrayNotifyWnd','NotifyIconOverflowWindow','TopLevelWindowForOverflowXamlIsland'})
def main():
 ap=argparse.ArgumentParser(description=__doc__);ap.add_argument('--observe',action='store_true',help='watch for the manual focus and menu steps');ap.add_argument('--seconds',type=int,default=60);ap.add_argument('--out',type=Path);a=ap.parse_args();r={'windows_build':sys.getwindowsversion().build,'attached_displays':metric(80),'real_tray_observation_requested':a.observe}
 if a.observe:
  print('在控制中心点「转到系统托盘」，选择一个测试图标并按 Shift+F10；观察器不发送按键。',flush=True)
  center=tray=menu=False; deadline=time.monotonic()+max(1,min(a.seconds,300));last_tray=0.0
  while time.monotonic()<deadline:
   now=time.monotonic();win=fg();gui=GUI();gui.cbSize=c.sizeof(gui)
   if not info(0,c.byref(gui)): time.sleep(.05);continue
   if 'HarborDesk' in kind(win) and 'Control' in kind(win): center=True
   if center and is_tray_focus(gui.focus):tray=True;last_tray=now
   if tray and now-last_tray<4 and gui.flags&0x1c and gui.menu:menu=True;break
   time.sleep(.05)
  r.update(control_center_seen=center,shell_tray_focus_seen=tray,subsequent_native_menu_seen=menu)
 t=json.dumps(r,indent=2); print(t)
 if a.out:
  with a.out.open('x',encoding='utf-8') as f:f.write(t+'\n')
 if a.observe and not menu: return 2
 return 0
if __name__=='__main__':sys.exit(main())
