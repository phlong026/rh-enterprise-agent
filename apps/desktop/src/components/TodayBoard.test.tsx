import {it,vi,expect} from "vitest";
import {fireEvent,render,screen,within} from "@testing-library/react";
import type {Header,Phase} from "../lib/trial";
import TodayBoard from "./TodayBoard";
const head=(status:Phase,day=0):Header=>({id:status,title:"任务 "+status,project:"",created_at:Date.now(),updated_at:Date.now()-day*86400000,status,revision:1,generation:2,skill_name:"",files:[]});
const props={rows:[head("review"),head("publishing"),head("preparing"),head("done"),head("failed"),head("cancelled"),head("awaiting",2)],onClose:vi.fn(),onOpen:vi.fn(),refresh:vi.fn(),error:"",loading:false};
it("AC07A 待确认、处理中、已完成只来自真实任务，历史不冒充完成",()=>{
 render(<TodayBoard {...props}/>);
 expect(screen.getByTestId("board-confirm").textContent).toContain("任务 review");
 expect(screen.getByTestId("board-confirm").textContent).toContain("待核对");
 expect(screen.getByTestId("board-working").textContent).toContain("任务 preparing");
 expect(screen.getByTestId("board-done").textContent).toContain("任务 done");
 expect(screen.queryByText("任务 failed")).toBeNull();
 expect(screen.queryByText("任务 awaiting")).toBeNull();
});
it("只能打开原任务，不能手动推进虚构状态",()=>{
 render(<TodayBoard {...props}/>);
 fireEvent.click(screen.getByText("任务 review"));expect(props.onOpen).toHaveBeenCalledWith("review");
 expect(screen.queryByText("推进")).toBeNull();
});
it("刷新期间拒绝重复点击",()=>{
 render(<TodayBoard {...props} loading/>);fireEvent.click(screen.getByLabelText("刷新今日任务"));expect(props.refresh).not.toHaveBeenCalled();
});
it("后端不可用时错误可见",()=>{render(<TodayBoard {...props} error="连接中断"/>);expect(screen.getByText("连接中断")).toBeTruthy();});
it("更新后的任务立即替换旧状态",()=>{
 const {rerender}=render(<TodayBoard {...props}/>);rerender(<TodayBoard {...props} rows={[head("done")]}/>);
 expect(screen.queryByText("任务 review")).toBeNull();expect(screen.getByText("任务 done")).toBeTruthy();
});
it("AC07 复核中的草稿只出现在处理中，停止复核后重新待确认，待核对成果不提前完成",()=>{
 const running:Header={...head("review"),progress:{phase:"inference",label:"企业模型正在复核",completed:0,total:0}};
 const uncertain:Header={...head("publishing"),progress:{phase:"inference",label:"不可显示的旧动作",completed:1,total:1}};
 const page=render(<TodayBoard {...props} rows={[running,uncertain]}/>);
 const confirmation=screen.getByTestId("board-confirm"),working=screen.getByTestId("board-working");
 expect(within(working).getByText("任务 review")).toBeTruthy();
 expect(working.textContent).toContain("企业模型正在复核");
 expect(working.textContent).not.toContain("0 / 0");
 expect(working.textContent).not.toContain("%");
 expect(screen.queryByRole("progressbar")).toBeNull();
 expect(confirmation.textContent).not.toContain("任务 review");
 expect(confirmation.textContent).toContain("待核对");
 expect(screen.queryByText("不可显示的旧动作")).toBeNull();
 expect(screen.getByTestId("board-done").textContent).toContain("暂无任务");
 page.rerender(<TodayBoard {...props} rows={[head("review"),head("publishing")]}/>);
 expect(working.textContent).toContain("暂无任务");
 expect(confirmation.textContent).toContain("任务 review");
});
it("AC07 回执步数更新只改变执行进度，不把核验中或已出草稿的任务当作完成",()=>{
 const open=vi.fn();
 const task:Header={...head("preparing"),progress:{phase:"executing",label:"核对上期进度",completed:1,total:3}};
 const view=render(<TodayBoard {...props} rows={[task]} onOpen={open}/>);
 const working=screen.getByTestId("board-working");
 const bar=within(working).getByRole("progressbar") as HTMLProgressElement;
 expect(bar.value).toBe(1);expect(bar.max).toBe(3);
 expect(working.textContent).toContain("1 / 3 步");
 fireEvent.click(screen.getByText("核对上期进度"));
 expect(open).toHaveBeenCalledWith(task.id);
 const verified:Header={...task,progress:{phase:"verifying",label:"复读草稿",completed:3,total:3}};
 view.rerender(<TodayBoard {...props} rows={[verified]} onOpen={open}/>);
 expect(working.textContent).toContain("复读草稿");
 expect((within(working).getByRole("progressbar") as HTMLProgressElement).value).toBe(3);
 expect(screen.getByTestId("board-done").textContent).toContain("暂无任务");
 view.rerender(<TodayBoard {...props} rows={[{...verified,status:"review"}]} onOpen={open}/>);
 expect(screen.queryByRole("progressbar")).toBeNull();
 expect(screen.queryByText("复读草稿")).toBeNull();
 expect(screen.getByTestId("board-confirm").textContent).toContain(task.title);
 expect(screen.getByTestId("board-done").textContent).toContain("暂无任务");
});
it("没有执行计划或步数不合法只显示宿主动作，不补估算百分比",()=>{
 const rows:Header[]=[[0,0],[1,0],[7,4],[-1,4],[1.2,3]].map(([completed,total],i)=>({
  ...head("preparing"),id:"check-"+i,progress:{phase:"planning",label:"正在核对输入 "+i,completed,total},
 }));
 render(<TodayBoard {...props} rows={rows}/>);
 for(const h of rows)expect(screen.getByText(h.progress!.label)).toBeTruthy();
 expect(screen.queryByRole("progressbar")).toBeNull();
 expect(screen.getByTestId("board-working").textContent).not.toContain("步");
 expect(screen.getByTestId("board-working").textContent).not.toContain("%");
});

it("AC30B 文件已有回执但企业费用未明时，整项待确认直到原请求结清",()=>{
 const row={...head("done"),fee_pending:true};
 const page=render(<TodayBoard {...props} rows={[row]}/>);
 expect(screen.getByTestId("board-confirm").textContent).toContain("费用待核对");
 expect(screen.getByTestId("board-done").textContent).not.toContain(row.title);
 page.rerender(<TodayBoard {...props} rows={[head("done")]}/>);
 expect(screen.getByTestId("board-done").textContent).toContain(row.title);
 expect(screen.getByTestId("board-confirm").textContent).not.toContain(row.title);
});

it("AC07B 重启后中断的草稿在待确认中提示，保留原任务入口",()=>{
 const row=head("interrupted");
 render(<TodayBoard {...props} rows={[row]}/>);
 const board=screen.getByTestId("board-confirm");
 expect(within(board).getByText("已中断")).toBeTruthy();
 fireEvent.click(within(board).getByText(row.title));
 expect(props.onOpen).toHaveBeenCalledWith(row.id);
 expect(screen.getByTestId("board-working").textContent).not.toContain(row.title);
});
