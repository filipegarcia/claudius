import { BrowserWindow, ipcMain, type IpcMainEvent } from "electron";

// Detached chats have their own title bar. Focus can change while a
// message is in flight, so target only the window that sent it.
function senderWindow(event: IpcMainEvent) {
  const win = BrowserWindow.fromWebContents(event.sender);
  return win && !win.isDestroyed() ? win : null;
}

export function registerWindowHandlers() {
  ipcMain.on("window:minimize", (event) => senderWindow(event)?.minimize());
  ipcMain.on("window:maximize", (event) => {
    const win = senderWindow(event);
    if (!win) return;
    if (win.isMaximized()) win.unmaximize();
    else win.maximize();
  });
  ipcMain.on("window:close", (event) => senderWindow(event)?.close());
}
