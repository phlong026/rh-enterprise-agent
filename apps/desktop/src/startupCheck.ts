// 宿主从命令行决定是否进入独立检查，URL、页面内容、本地存储都无法启用。
export async function startDesktopCheck(mode:()=>Promise<unknown>,run:()=>Promise<void>){
  if(await mode()===true)await run();
}
