import { EventEmitter } from "node:events";
import { expect, test, vi } from "vitest";

const { expose, fromWebContents, send } = vi.hoisted(() => ({
  expose: vi.fn(),
  fromWebContents: vi.fn(),
  send: vi.fn(),
}));

vi.mock("electron", () => ({
  BrowserWindow: { fromWebContents },
  contextBridge: { exposeInMainWorld: expose },
  ipcRenderer: { send },
  ipcMain: new EventEmitter(),
}));

import { ipcMain } from "electron";
import "@/electron/preload";
import { registerWindowHandlers } from "@/electron/ipc/window";

test("title bar controls act only on the sending window and ignore stale messages", () => {
  const sender = {};
  const chat = {
    minimize: vi.fn(),
    maximize: vi.fn(),
    unmaximize: vi.fn(),
    close: vi.fn(),
    isMaximized: vi.fn().mockReturnValueOnce(false).mockReturnValueOnce(true),
    isDestroyed: vi.fn().mockReturnValue(false),
  };
  fromWebContents.mockImplementation((contents) => contents === sender ? chat : null);
  send.mockImplementation((topic) => ipcMain.emit(topic, { sender }));
  registerWindowHandlers();
  const controls = expose.mock.calls[0][1].window;

  controls.minimize();
  expect(chat.minimize).toHaveBeenCalledOnce();
  controls.maximize();
  expect(chat.maximize).toHaveBeenCalledOnce();
  expect(chat.unmaximize).not.toHaveBeenCalled();
  controls.maximize();
  expect(chat.unmaximize).toHaveBeenCalledOnce();
  controls.close();
  expect(chat.close).toHaveBeenCalledOnce();

  chat.isDestroyed.mockReturnValue(true);
  controls.close();
  expect(chat.close).toHaveBeenCalledOnce();
  fromWebContents.mockReturnValue(null);
  controls.minimize();
  controls.maximize();
  expect(chat.minimize).toHaveBeenCalledOnce();
  expect(chat.isMaximized).toHaveBeenCalledTimes(2);
});
