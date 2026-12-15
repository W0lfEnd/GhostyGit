if (-not ('PushSmokeInput' -as [type])) {
Add-Type @'
using System;
using System.Text;
using System.Runtime.InteropServices;
public static class PushSmokeInput {
 public delegate bool Callback(IntPtr w,IntPtr p);
 [DllImport("user32.dll")] public static extern bool EnumWindows(Callback callback,IntPtr p);
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr w,StringBuilder text,int count);
 [DllImport("user32.dll")] public static extern bool IsWindow(IntPtr w);
 [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr w);
 [DllImport("user32.dll")] public static extern bool IsWindowEnabled(IntPtr w);
 [DllImport("user32.dll")] public static extern IntPtr GetWindow(IntPtr w,uint command);
 [StructLayout(LayoutKind.Sequential)] public struct Point { public int X,Y; }
 [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr w,ref Point point);
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern IntPtr SendMessageW(IntPtr w,uint m,IntPtr p,IntPtr l);
 [DllImport("kernel32.dll")] public static extern uint GetCurrentThreadId();
 [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr w,out uint pid);
 [DllImport("user32.dll")] public static extern bool AttachThreadInput(uint a,uint b,bool attach);
 [DllImport("user32.dll")] public static extern bool GetKeyboardState(byte[] state);
 [DllImport("user32.dll")] public static extern bool SetKeyboardState(byte[] state);
 [DllImport("user32.dll")] public static extern uint MapVirtualKey(uint key,uint type);
 [DllImport("user32.dll")] public static extern IntPtr GetKeyboardLayout(uint thread);
 public static IntPtr Find(uint process,string title) {
   return FindCore(process,title,IntPtr.Zero);
 }
 public static IntPtr FindMain(uint process) {
   return FindCore(process,null,IntPtr.Zero);
 }
 public static IntPtr FindOwned(uint process,string title,IntPtr owner) {
   return FindCore(process,title,owner);
 }
 static IntPtr FindCore(uint process,string title,IntPtr owner) {
   IntPtr found=IntPtr.Zero;
   EnumWindows((w,p)=>{uint pid;GetWindowThreadProcessId(w,out pid);if(pid!=process||!IsWindowVisible(w))return true;
     if(owner!=IntPtr.Zero&&GetWindow(w,4)!=owner)return true;
     var text=new StringBuilder(512);GetWindowText(w,text,512);string caption=text.ToString();
     bool matches=title==null
       ? GetWindow(w,4)==IntPtr.Zero && (caption=="GhostyGit" || caption.EndsWith(" — GhostyGit",StringComparison.Ordinal))
       : caption==title;
     if(matches){found=w;return false;}return true;},IntPtr.Zero);
   return found;
 }
 static void Modifiers(IntPtr w,bool shift,bool control,Action action,bool alt=false) {
   uint pid;uint target=GetWindowThreadProcessId(w,out pid),caller=GetCurrentThreadId();
   if(!AttachThreadInput(caller,target,true))throw new Exception("Cannot attach the isolated input queues.");
   byte[] previous=new byte[256];
   try {if(!GetKeyboardState(previous))throw new Exception("Cannot read the keyboard state.");
     byte[] state=new byte[256];if(shift)state[16]=state[160]=128;if(control)state[17]=state[162]=128;if(alt)state[18]=state[164]=128;
     if(!SetKeyboardState(state))throw new Exception("Cannot set the test keyboard state.");action();
   } finally {SetKeyboardState(previous);AttachThreadInput(caller,target,false);}
 }
 public static void Click(IntPtr w,int x,int y) {
   ClickModified(w,x,y,false,false);
 }
 public static void ClickModified(IntPtr w,int x,int y,bool shift,bool control) {
   Modifiers(w,shift,control,()=>{var p=new IntPtr(x+(y<<16));int flags=(shift?4:0)|(control?8:0);SendMessageW(w,0x200,new IntPtr(flags),p);SendMessageW(w,0x201,new IntPtr(flags|1),p);SendMessageW(w,0x202,new IntPtr(flags),p);});
 }
 public static void Drag(IntPtr w,int x1,int y1,int x2,int y2) {
   Modifiers(w,false,false,()=>{var a=new IntPtr((x1&0xffff)+(y1<<16));var b=new IntPtr((x2&0xffff)+(y2<<16));SendMessageW(w,0x200,IntPtr.Zero,a);SendMessageW(w,0x201,new IntPtr(1),a);SendMessageW(w,0x200,new IntPtr(1),b);SendMessageW(w,0x202,IntPtr.Zero,b);});
 }
 public static void Wheel(IntPtr w,int x,int y,int delta,bool horizontal=false) {
   Modifiers(w,false,false,()=>{var point=new Point{X=x,Y=y};if(!ClientToScreen(w,ref point))throw new Exception("Cannot locate the isolated test window.");SendMessageW(w,0x200,IntPtr.Zero,new IntPtr(x+(y<<16)));SendMessageW(w,horizontal?0x20Eu:0x20Au,new IntPtr(delta<<16),new IntPtr((point.X&0xffff)+(point.Y<<16)));});
 }
 public static void RightClick(IntPtr w,int x,int y) {
   Modifiers(w,false,false,()=>{var p=new IntPtr(x+(y<<16));SendMessageW(w,0x200,IntPtr.Zero,p);SendMessageW(w,0x204,new IntPtr(2),p);SendMessageW(w,0x205,IntPtr.Zero,p);});
 }
 static void SendKeyMessage(IntPtr w,int key,bool down,bool system=false) {
   int scan=(int)MapVirtualKey((uint)key,0),flags=1+(scan<<16);if(key>=33&&key<=40)flags|=0x01000000;
   if(system)flags|=0x20000000;
   if(!down)flags=unchecked(flags|(int)0xC0000000);
   SendMessageW(w,down?(system?0x104u:0x100u):(system?0x105u:0x101u),new IntPtr(key),new IntPtr(flags));
 }
 static void SendKey(IntPtr w,int key,bool system=false) {SendKeyMessage(w,key,true,system);SendKeyMessage(w,key,false,system);}
 public static void Key(IntPtr w,int key,bool shift=false,bool control=false) {
   if(Environment.GetEnvironmentVariable("RUSTGIT_INPUT_DIAGNOSTICS")=="1") {
     uint pid;uint thread=GetWindowThreadProcessId(w,out pid);
     System.Console.WriteLine("TEST_KEY key={0} shift={1} control={2} layout=0x{3:x}",key,shift,control,GetKeyboardLayout(thread).ToInt64());
   }
   Modifiers(w,shift,control,()=>{
     bool diagnostics=Environment.GetEnvironmentVariable("RUSTGIT_INPUT_DIAGNOSTICS")=="1";var state=new byte[256];
     if(diagnostics){GetKeyboardState(state);System.Console.WriteLine("TEST_STATE before key={0} ctrl={1} alt={2}",key,state[17],state[18]);}
     SendKey(w,key);
     if(diagnostics){GetKeyboardState(state);System.Console.WriteLine("TEST_STATE after key={0} ctrl={1} alt={2}",key,state[17],state[18]);}
   });
 }
 public static void Keys(IntPtr w,int[] keys) {Modifiers(w,false,false,()=>{foreach(int key in keys)SendKey(w,key);});}
 public static void AltKey(IntPtr w,int key,bool shift=false) {Modifiers(w,shift,false,()=>SendKey(w,key,true),true);}
 public static void ControlAltKey(IntPtr w,int key) {
   Modifiers(w,false,true,()=>SendKey(w,key,true),true);
   Modifiers(w,false,false,()=>{SendKeyMessage(w,18,false,true);SendKeyMessage(w,17,false);});
 }
 public static void Move(IntPtr w,int x,int y) {SendMessageW(w,0x200,IntPtr.Zero,new IntPtr(x+(y<<16)));}
 public static void WithControl(IntPtr w,Action inspect) {
   try {Modifiers(w,false,true,()=>{SendKeyMessage(w,17,true);inspect();});}
   finally {Modifiers(w,false,false,()=>SendKeyMessage(w,17,false));}
 }
 // Send plain navigation keys without joining mouse input queues.
 public static void DirectKeys(IntPtr w,int[] keys) {foreach(int key in keys)SendKey(w,key);}
 public static void Type(IntPtr w,string text) {foreach(char c in text)SendMessageW(w,0x102,new IntPtr(c),IntPtr.Zero);}
}
'@
}

