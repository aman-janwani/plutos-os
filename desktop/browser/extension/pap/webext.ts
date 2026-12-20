// The parts of Firefox's add-on API (the `browser` object) that the PAP
// scripts use, typed by hand: the UI's TypeScript has no add-on types. Each
// script declares `browser` itself, so nothing here is global.

export interface Listener<A extends unknown[]> {
  addListener(cb: (...args: A) => void): void;
  removeListener(cb: (...args: A) => void): void;
}

export interface Tab {
  id?: number;
  windowId: number;
  active: boolean;
  incognito: boolean;
  url?: string;
  status?: string;
}

export interface MessageSender {
  id?: string;
  tab?: Tab;
  frameId?: number;
  url?: string;
  origin?: string;
}

export interface Port {
  name: string;
  sender?: MessageSender;
  error?: { message: string } | null;
  postMessage(msg: unknown): void;
  disconnect(): void;
  onMessage: Listener<[unknown, Port]>;
  onDisconnect: Listener<[Port]>;
}

export interface Browser {
  runtime: {
    id: string;
    connect(info: { name: string }): Port;
    connectNative(app: string): Port;
    getURL(path: string): string;
    onConnect: Listener<[Port]>;
    onStartup: Listener<[]>;
    onInstalled: Listener<[unknown]>;
    onMessage: {
      addListener(cb: (msg: unknown, sender: MessageSender) => Promise<unknown> | undefined): void;
    };
  };
  permissions: {
    contains(p: { data_collection: string[] }): Promise<boolean>;
    onAdded: Listener<[unknown]>;
    onRemoved: Listener<[unknown]>;
  };
  tabs: {
    get(id: number): Promise<Tab>;
    query(q: { active?: boolean; windowType?: string }): Promise<Tab[]>;
    getZoom(id: number): Promise<number>;
    onActivated: Listener<[{ tabId: number; previousTabId?: number; windowId: number }]>;
    onUpdated: Listener<[number, { url?: string; status?: string }, Tab]>;
    onRemoved: Listener<[number, unknown]>;
    onAttached: Listener<[number, unknown]>;
    onDetached: Listener<[number, unknown]>;
    onZoomChange: Listener<[{ tabId: number; newZoomFactor: number }]>;
  };
  alarms: {
    create(name: string, info: { delayInMinutes: number }): void;
    onAlarm: Listener<[{ name: string }]>;
  };
  windows: {
    get(id: number): Promise<{ id?: number; state?: string; incognito: boolean }>;
    onFocusChanged: Listener<[number]>;
  };
  scripting: {
    executeScript(
      o:
        | { target: { tabId: number; frameIds?: number[] }; files: string[] }
        | { target: { tabId: number; frameIds?: number[] }; func: (...args: string[]) => void; args: string[] },
    ): Promise<unknown[]>;
  };
}
