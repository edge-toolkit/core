let socketType = window.WebSocket;
let timeout = window.setTimeout.bind(window);
let imageSource = null;
let imageUrl = "";
let requested = [];
let peers = [];
let scenario = "";

// skipcq: JS-0833 -- browser fixture is an ES module; script-mode parsing is a false positive
export function openPictureBrowser(idle) {
  if (imageSource) closePictureBrowser();
  scenario = "";
  socketType = window.WebSocket;
  timeout = window.setTimeout;
  imageSource = Object.getOwnPropertyDescriptor(HTMLImageElement.prototype, "src");
  requested = [];
  peers = [];
  const elements = { "module-output": "textarea", "video-output-canvas": "canvas" };
  for (const [id, tag] of Object.entries(elements)) {
    document.getElementById(id)?.remove();
    const node = document.createElement(tag);
    node.id = id;
    document.body.append(node);
  }
  const picture = document.createElement("canvas");
  picture.width = 2;
  picture.height = 2;
  picture.getContext("2d").fillRect(0, 0, 2, 2);
  imageUrl = picture.toDataURL();
  Object.defineProperty(HTMLImageElement.prototype, "src", {
    ...imageSource,
    set(value) {
      requested.push(value);
      const local = value.startsWith("/storage/") ? (value.endsWith("bad.png") ? "data:,broken" : imageUrl) : value;
      imageSource.set.call(this, local);
    },
  });
  window.WebSocket = class extends socketType {
    constructor() {
      super("ws://127.0.0.1:8080/ws");
      peers.push(this);
      let delayed = false;
      this.addEventListener("message", (event) => {
        if (typeof event.data !== "string" || JSON.parse(event.data).type !== "et-connect-ack") return;
        if (scenario === "no-id") event.stopImmediatePropagation();
        if (scenario === "delayed-id" && !delayed) {
          delayed = true;
          event.stopImmediatePropagation();
          timeout(() => this.dispatchEvent(new MessageEvent("message", { data: event.data })), 20);
        }
      });
    }
    send(value) {
      if (scenario === "send-error" && JSON.parse(value).event?.type === "et.pic_viewer.displayed") {
        throw new Error("picture event send failed");
      }
      super.send(value);
    }
  };
  window.setTimeout = (fn, delay, ...rest) => {
    const quick = idle || scenario === "no-id" || scenario === "delayed-id" || scenario === "busy";
    return timeout(fn, quick && delay === 100 ? 0 : delay, ...rest);
  };
}

export function configurePicture(mode) {
  scenario = mode;
}

export function picturePeersClosed() {
  return peers.every((peer) => peer.readyState === WebSocket.CLOSED);
}

export function fillPictureQueue() {
  const message = { kind: "pyeye1_capture_stored", filename: "frame.png", url: "/storage/camera/frame.png" };
  const frame = { type: "et-agent-message", message_id: "test-capture", from_agent_id: "camera", message };
  frame.scope = "broadcast";
  frame.server_received_at = new Date().toISOString();
  for (let index = 0; index < 3001; index++) {
    peers[0].dispatchEvent(new MessageEvent("message", { data: JSON.stringify(frame) }));
  }
}

export function pictureStatus() {
  return document.getElementById("module-output").value;
}

export function requestedPictures() {
  return JSON.stringify(requested);
}

export function replacePictureCanvas(wrongType) {
  document.getElementById("video-output-canvas").remove();
  if (wrongType) {
    const invalid = document.createElement("div");
    invalid.id = "video-output-canvas";
    document.body.append(invalid);
  }
}

export function closePictureBrowser() {
  for (const peer of peers) peer.close();
  window.WebSocket = socketType;
  window.setTimeout = timeout;
  Object.defineProperty(HTMLImageElement.prototype, "src", imageSource);
  document.getElementById("module-output")?.remove();
  document.getElementById("video-output-canvas")?.remove();
  imageSource = null;
}
