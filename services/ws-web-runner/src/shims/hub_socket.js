// Gives a module's own websocket to its hub the runner's WS_AGENT_ID and its rejoin of a lost hub.
//
// A module opens its hub connection itself, in whatever language it is written in, so the runner wraps
// globalThis.WebSocket: a socket to __ET_WS_URL is a HubSocket, which behaves as a WebSocket to the module and outlives
// the native socket under it. Until the hub acks one, an et-connect the module sends asks for __ET_WS_AGENT_ID when
// that is set. When the hub is lost the module sees no close: the HubSocket opens a new socket, sends et-connect for
// the id the hub acked, and hands the module the new et-connect-ack, while what the module sends meanwhile waits and
// goes out in order. It gives up once __ET_WS_RECONNECT_TIMEOUT_MS has passed, null keeping on until the hub is back
// and 0 not rejoining at all, and only then does the module see the close. A browser socket cannot see the status a
// refused upgrade answers with, so an evicted module keeps trying until that timeout, where the native runners stop.
//
// Loaded after main.js by `shim_js()` in runtime.rs.
if (typeof globalThis.WebSocket === "function" && typeof globalThis.__ET_WS_URL === "string") {
  const NativeWebSocket = globalThis.WebSocket;
  const hubHref = new URL(globalThis.__ET_WS_URL).href;
  const requestedId = globalThis.__ET_WS_AGENT_ID ?? null;
  const reconnectMs = globalThis.__ET_WS_RECONNECT_TIMEOUT_MS ?? null;
  const MIN_RETRY_MS = 250;
  const MAX_RETRY_MS = 5000;
  const [CONNECTING, OPEN, CLOSED] = [0, 1, 3];

  const isHub = (url) => {
    try {
      return new URL(String(url)).href === hubHref;
    } catch {
      return false;
    }
  };

  class HubSocket extends EventTarget {
    static CONNECTING = CONNECTING;
    static OPEN = OPEN;
    static CLOSING = 2;
    static CLOSED = CLOSED;
    CONNECTING = CONNECTING;
    OPEN = OPEN;
    CLOSING = 2;
    CLOSED = CLOSED;
    onopen = null;
    onmessage = null;
    onerror = null;
    onclose = null;
    #url;
    #socket;
    #binaryType = "blob";
    // "joining" until the first socket opens, then "live"; "rejoining" while the hub is lost, and "closed" for good.
    #phase = "joining";
    #agentId = null;
    #byModule = false;
    #queue = [];
    #retryMs = MIN_RETRY_MS;
    #timer = null;
    #expiry = null;

    constructor(url, protocols) {
      super();
      this.#url = url;
      this.#attach(new NativeWebSocket(url, protocols));
    }

    // The decoded et-* frame `data` carries, or null for a binary frame or anything that is not JSON.
    static #decode(data) {
      if (typeof data !== "string") {
        return null;
      }
      try {
        return JSON.parse(data);
      } catch {
        return null;
      }
    }

    get url() {
      return this.#socket?.url ?? String(this.#url);
    }

    get protocol() {
      return this.#socket?.protocol ?? "";
    }

    get extensions() {
      return this.#socket?.extensions ?? "";
    }

    // Frames queued during a rejoin are bytes the module has sent and the hub has not, as the native count's are.
    get bufferedAmount() {
      const queued = this.#queue.reduce((total, frame) => total + HubSocket.#byteLength(frame), 0);
      return (this.#socket?.bufferedAmount ?? 0) + queued;
    }

    static #byteLength(frame) {
      if (typeof frame === "string") {
        return new TextEncoder().encode(frame).byteLength;
      }
      return frame.byteLength ?? frame.size ?? 0;
    }

    get binaryType() {
      return this.#binaryType;
    }

    set binaryType(value) {
      this.#binaryType = value;
      if (this.#socket) {
        this.#socket.binaryType = value;
      }
    }

    get readyState() {
      if (this.#phase === "rejoining") {
        return OPEN;
      }
      if (this.#phase === "closed") {
        return CLOSED;
      }
      return this.#socket.readyState;
    }

    // skipcq: JS-R1005 -- WebSocket shim; complexity 6 is within the repo's own ceiling of 10
    send(data) {
      const frame = HubSocket.#decode(data);
      let out = data;
      if (this.#agentId === null && requestedId !== null && frame?.type === "et-connect") {
        out = JSON.stringify({ ...frame, agent_id: requestedId });
      }
      if (this.#phase === "rejoining") {
        this.#queue.push(out);
      } else if (this.#phase !== "closed") {
        this.#socket.send(out);
      }
    }

    close(code, reason) {
      this.#byModule = true;
      if (this.#phase === "rejoining") {
        this.#abandon(new CloseEvent("close", { code: code ?? 1000, reason: reason ?? "", wasClean: true }));
      } else if (this.#phase !== "closed") {
        this.#socket.close(code, reason);
      }
    }

    #attach(socket) {
      this.#socket = socket;
      socket.binaryType = this.#binaryType;
      socket.addEventListener("open", () => socket === this.#socket && this.#opened());
      socket.addEventListener("message", (event) => socket === this.#socket && this.#received(event));
      socket.addEventListener("error", () => socket === this.#socket && this.#errored());
      socket.addEventListener("close", (event) => socket === this.#socket && this.#closed(event));
    }

    #emit(event) {
      this.dispatchEvent(event);
      this[`on${event.type}`]?.(event);
    }

    #opened() {
      if (this.#phase === "joining") {
        this.#phase = "live";
        this.#emit(new Event("open"));
      } else {
        this.#socket.send(JSON.stringify({ type: "et-connect", agent_id: this.#agentId }));
      }
    }

    #received(event) {
      const frame = HubSocket.#decode(event.data);
      if (frame?.type === "et-connect-ack" && typeof frame.agent_id === "string") {
        this.#agentId = frame.agent_id;
        if (this.#phase === "rejoining") {
          this.#rejoined();
        }
      }
      this.#emit(new MessageEvent("message", { data: event.data, origin: event.origin }));
    }

    #errored() {
      if (this.#phase !== "rejoining") {
        this.#emit(new Event("error"));
      }
    }

    // skipcq: JS-R1005 -- WebSocket shim; complexity 8 is within the repo's own ceiling of 10
    #closed(event) {
      const lost = this.#phase === "live" || this.#phase === "rejoining";
      if (this.#byModule || !lost || this.#agentId === null || reconnectMs === 0) {
        this.#finish(new CloseEvent("close", { code: event.code, reason: event.reason, wasClean: event.wasClean }));
        return;
      }
      if (this.#phase === "live") {
        console.warn(`lost the hub; rejoining as ${String(this.#agentId)}`);
        this.#phase = "rejoining";
        this.#retryMs = MIN_RETRY_MS;
        // Its own timer, since a replacement that opens and never acks fires no close to check a deadline on.
        if (reconnectMs !== null) {
          this.#expiry = setTimeout(() => this.#expired(), reconnectMs);
        }
      }
      this.#timer = setTimeout(() => this.#attach(new NativeWebSocket(this.#url)), this.#retryMs);
      this.#retryMs = Math.min(this.#retryMs * 2, MAX_RETRY_MS);
    }

    #expired() {
      console.warn("could not rejoin the hub in time; closing");
      this.#abandon(new CloseEvent("close", { code: 1006, reason: "", wasClean: false }));
    }

    #rejoined() {
      clearTimeout(this.#expiry);
      this.#phase = "live";
      for (const frame of this.#queue.splice(0)) {
        this.#socket.send(frame);
      }
    }

    // Ends a rejoin: drops any socket still connecting, whose events then no longer reach the module, and closes.
    #abandon(event) {
      const pending = this.#socket;
      this.#socket = null;
      pending?.close();
      this.#finish(event);
    }

    #finish(event) {
      clearTimeout(this.#timer);
      clearTimeout(this.#expiry);
      this.#phase = "closed";
      this.#queue = [];
      this.#emit(event);
    }
  }

  globalThis.WebSocket = new Proxy(NativeWebSocket, {
    construct(target, args, newTarget) {
      if (isHub(args[0])) {
        return new HubSocket(...args);
      }
      return Reflect.construct(target, args, newTarget === globalThis.WebSocket ? target : newTarget);
    },
  });
}
