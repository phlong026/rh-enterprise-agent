import {it,vi,expect} from "vitest";
import {fireEvent,render,screen} from "@testing-library/react";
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
