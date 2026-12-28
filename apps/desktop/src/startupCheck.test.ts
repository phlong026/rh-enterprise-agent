import {it,expect,vi} from "vitest";
import {startDesktopCheck} from "./startupCheck";

it("普通启动不进入隔离验收，不产生样例或写文件", async()=>{
  const mode=vi.fn(async()=>false);
  const run=vi.fn();
  await startDesktopCheck(mode,run);
  expect(mode).toHaveBeenCalledTimes(1);
  expect(run).not.toHaveBeenCalled();
});
it("仅宿主明确指定的隔离模式才启动界面验收",async()=>{
  const run=vi.fn(async()=>{});
  await startDesktopCheck(async()=>true,run);
  expect(run).toHaveBeenCalledTimes(1);
});
it("宿主返回未知值不能触发样例",async()=>{
  const run=vi.fn();
  await startDesktopCheck(async()=>"false",run);
  expect(run).not.toHaveBeenCalled();
});
