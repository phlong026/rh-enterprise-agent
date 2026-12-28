// T07 今日任务看板测试（AC07A 分组、AC07B 陈旧事件防护的前端口径）。
import { expect, it, vi, beforeEach } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import TodayBoardView from "./TodayBoard";
import { advanceTask, todayBoard, type TodayBoard as Board } from "../lib/bridge";

vi.mock("../lib/bridge", () => ({
  todayBoard: vi.fn(),
  advanceTask: vi.fn(),
}));

const boardFixture: Board = {
  waiting_confirm: [
    { task_id: "t-weekly", title: "整理项目周报", status: "waiting_confirm", last_seq: 3 },
  ],
  running: [
    { task_id: "t-photo", title: "核对现场照片", status: "running", last_seq: 2 },
  ],
  done: [
    { task_id: "t-audit", title: "核对本月收款", status: "done", last_seq: 3 },
    { task_id: "t-old", title: "审阅采购合同", status: "cancelled", last_seq: 5 },
  ],
};

beforeEach(() => {
  vi.mocked(todayBoard).mockReset();
  vi.mocked(advanceTask).mockReset();
  vi.mocked(todayBoard).mockResolvedValue(boardFixture);
});

it("AC07A 三组正确渲染：草稿只在待确认，历史带状态标记", async () => {
  render(<TodayBoardView />);
  await waitFor(() => {
    expect(screen.getByTestId("group-waiting").textContent).toContain("整理项目周报");
  });
  expect(screen.getByTestId("group-running").textContent).toContain("核对现场照片");
  expect(screen.getByTestId("group-done").textContent).toContain("核对本月收款");
  // 失败与取消保留历史并显示标记
  expect(screen.getByTestId("group-done").textContent).toContain("已取消");
  // 待确认组卡片有"确认完成"动作
  expect(screen.getByTestId("card-t-weekly").textContent).toContain("确认完成");
});

it("推进调用核验事件并用返回的新看板重绘", async () => {
  const nextBoard: Board = {
    waiting_confirm: [],
    running: [],
    done: [...boardFixture.done, { ...boardFixture.waiting_confirm[0], status: "done" }],
  };
  vi.mocked(advanceTask).mockResolvedValue(nextBoard);
  render(<TodayBoardView />);
  await waitFor(() => screen.getByTestId("card-t-weekly"));

  fireEvent.click(screen.getByText("确认完成"));
  await waitFor(() => {
    expect(vi.mocked(advanceTask)).toHaveBeenCalledWith("t-weekly", "task.done");
    // 待确认组清空，任务进入已完成
    expect(screen.getByTestId("group-waiting").textContent).toContain("暂无");
    expect(screen.getByTestId("group-done").textContent).toContain("整理项目周报");
  });
});

it("推进期间按钮禁用（单飞防重）", async () => {
  vi.mocked(advanceTask).mockReturnValue(new Promise(() => {}));
  render(<TodayBoardView />);
  await waitFor(() => screen.getByTestId("card-t-weekly"));

  const button = screen.getByText("确认完成");
  fireEvent.click(button);
  expect((button as HTMLButtonElement).disabled).toBe(true);
});

it("后端不可用时错误可见", async () => {
  vi.mocked(todayBoard).mockRejectedValue("存储不可用");
  render(<TodayBoardView />);
  await waitFor(() => {
    expect(screen.getByTestId("board-error").textContent).toContain("存储不可用");
  });
});

it("refreshToken 变化时重新拉取看板（提交新任务后自动刷新）", async () => {
  const { rerender } = render(<TodayBoardView refreshToken={0} />);
  await waitFor(() => expect(vi.mocked(todayBoard)).toHaveBeenCalledTimes(1));

  rerender(<TodayBoardView refreshToken={1} />);
  await waitFor(() => expect(vi.mocked(todayBoard)).toHaveBeenCalledTimes(2));
});
