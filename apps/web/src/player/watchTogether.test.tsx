import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Room, ServerEvent } from "@/api/types";
import { apiError, mockApi, type FakeRequest } from "@/test/render";
import { useWatchTogether, type RoomNews, type TogetherPlayer } from "./watchTogether";

const listeners = vi.hoisted(() => new Set<(ev: ServerEvent) => void>());
vi.mock("@/api/events", () => ({
  onServerEvent: (listener: (ev: ServerEvent) => void) => {
    listeners.add(listener);
    return () => listeners.delete(listener);
  },
}));

/** As much of a video element as following a room takes; what it is told to do, it says as a browser does. */
class FakeVideo extends EventTarget {
  currentTime = 600;
  paused = false;
  ended = false;
  seeking = false;
  readyState = 4;
  playbackRate = 1;
  blocked = false;
  play() {
    if (this.blocked) return Promise.reject(new DOMException("a click first", "NotAllowedError"));
    if (this.paused) {
      this.paused = false;
      queueMicrotask(() => this.dispatchEvent(new Event("play")));
    }
    return Promise.resolve();
  }
  pause() {
    if (this.paused) return;
    this.paused = true;
    queueMicrotask(() => this.dispatchEvent(new Event("pause")));
  }
}

const ann = { id: "ann", name: "Ann", state: "ready" as const };
const ben = { id: "ben", name: "Ben", state: "ready" as const };

function makeRoom(change: Partial<Room> = {}): Room {
  return {
    code: "K7QWX2MP",
    item_id: 7,
    member_id: "ben",
    host_id: "ann",
    members: [ann, ben],
    playing: true,
    waiting: false,
    position_ms: 600_000,
    revision: 0,
    ...change,
  };
}

let video: FakeVideo;
/** The room as the server has it: each answer is this. */
let server: Room;
let requests: FakeRequest[];
let news: RoomNews[];
let codes: (string | null)[];
let gone: boolean;

const settle = (ms = 0) => act(() => vi.advanceTimersByTimeAsync(ms));
const send = async (ev: ServerEvent) => {
  act(() => listeners.forEach((listener) => listener(ev)));
  await settle();
};
const sent = (what: "report" | "command") => requests.filter((r) => r.path.endsWith(`/${what}`)).map((r) => r.body);

async function follow(initial: Room | null, change: Partial<TogetherPlayer> = {}) {
  if (initial) server = initial;
  const seat = `/api/rooms/K7QWX2MP/members/${server.member_id}`;
  const answer = () => (gone ? apiError(404, "not_found", "no such room") : server);
  requests = mockApi({
    "POST /api/rooms": answer,
    [`POST ${seat}/report`]: answer,
    [`POST ${seat}/command`]: answer,
    [`DELETE ${seat}`]: () => undefined,
  });
  const player: TogetherPlayer = {
    videoRef: { current: video as unknown as HTMLVideoElement },
    itemId: 7,
    shown: () => true,
    position: () => video.currentTime,
    goTo: (seconds) => {
      video.currentTime = seconds;
    },
    needsGesture: false,
    onNeedsGesture: vi.fn(),
    halted: false,
    onNews: (item) => news.push(item),
    onRoom: (code) => codes.push(code),
    ...change,
  };
  const hook = renderHook(() => useWatchTogether(player, initial));
  await settle();
  return { ...hook, player };
}

beforeEach(() => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "performance", "Date"] });
  video = new FakeVideo();
  server = makeRoom();
  [news, codes, gone] = [[], [], false];
});
afterEach(() => {
  vi.useRealTimers();
  listeners.clear();
});

describe("a member", () => {
  it("plays a little faster to make up a small gap, and seeks over a large one", async () => {
    video.currentTime = 599;
    await follow(makeRoom());
    expect(video.playbackRate).toBe(1.05);
    expect(video.currentTime).toBe(599);

    video.currentTime = 500;
    server = makeRoom({ position_ms: 650_000 });
    await settle(6_000);
    expect(video.currentTime).toBeGreaterThanOrEqual(650);
  });

  it("goes where the host seeks at once, and says that it is there", async () => {
    await follow(makeRoom());
    server = makeRoom({ position_ms: 1_200_000, revision: 1, waiting: true });
    await send({ type: "room_state", code: "K7QWX2MP", playing: true, waiting: true, position_ms: 1_200_000, revision: 1 });
    expect(video.currentTime).toBe(1_200);
    expect(video.paused).toBe(true);
    await settle(2_000);
    expect(sent("report").at(-1)).toMatchObject({ state: "ready", revision: 1 });
    expect(sent("command")).toEqual([]);

    server = makeRoom({ position_ms: 1_200_000, revision: 1 });
    await send({ type: "room_state", code: "K7QWX2MP", playing: true, waiting: false, position_ms: 1_200_000, revision: 1 });
    expect(video.paused).toBe(false);
  });

  it("isn't taken back by an event older than what it knows, nor by another room's", async () => {
    await follow(makeRoom({ revision: 3 }));
    await send({ type: "room_state", code: "K7QWX2MP", playing: false, waiting: false, position_ms: 5_000, revision: 2 });
    await send({ type: "room_state", code: "OTHER234", playing: false, waiting: false, position_ms: 5_000, revision: 9 });
    expect(video.paused).toBe(false);
  });

  it("pauses alone, and catches up when it wants to", async () => {
    const { result } = await follow(makeRoom());
    video.pause();
    await settle();
    expect(result.current.away).toBe(true);
    expect(sent("report").at(-1)).toMatchObject({ state: "away" });
    expect(sent("command")).toEqual([]);

    server = makeRoom({ position_ms: 660_000 });
    await settle(4_000);
    expect(video.paused).toBe(true);
    act(() => result.current.follower.catchUp());
    await settle();
    expect(result.current.away).toBe(false);
    expect(video.paused).toBe(false);
    expect(video.currentTime).toBeGreaterThanOrEqual(660);
  });

  it("may seek only while it isn't with the room", async () => {
    const { result } = await follow(makeRoom());
    expect(result.current.follower.maySeek()).toBe(false);
    video.pause();
    await settle();
    expect(result.current.follower.maySeek()).toBe(true);
  });

  it("says that it waits for media, but for a hiccup", async () => {
    await follow(makeRoom());
    await settle(6_000);
    video.readyState = 2;
    video.dispatchEvent(new Event("waiting"));
    await settle(200);
    video.readyState = 4;
    video.dispatchEvent(new Event("canplay"));
    await settle(1_000);
    expect(sent("report").some((body) => (body as { state: string }).state === "buffering")).toBe(false);

    video.readyState = 2;
    video.dispatchEvent(new Event("waiting"));
    await settle(600);
    expect(sent("report").at(-1)).toMatchObject({ state: "buffering" });
  });

  it("asks for a click where the browser wants one", async () => {
    video.paused = true;
    video.blocked = true;
    const { player } = await follow(makeRoom());
    expect(player.onNeedsGesture).toHaveBeenCalled();
  });

  it("plays on by itself once the room is over", async () => {
    video.currentTime = 599;
    const { result } = await follow(makeRoom());
    gone = true;
    await settle(2_000);
    expect(result.current.room).toBeNull();
    expect(news).toEqual([{ kind: "over" }]);
    expect(codes).toEqual([null]);
    expect([video.paused, video.playbackRate]).toEqual([false, 1]);
  });

  it("hears who comes and goes, and that it is in charge", async () => {
    const { result } = await follow(makeRoom());
    const cat = { id: "cat", name: "Cat", state: "joining" as const };
    await send({ type: "room_changed", code: "K7QWX2MP", host_id: "ben", members: [ben, cat] });
    expect(news).toEqual([{ kind: "joined", name: "Cat" }, { kind: "left", name: "Ann" }, { kind: "host" }]);
    expect(result.current.isHost).toBe(true);
  });

  it("leaves as the player closes", async () => {
    const { unmount } = await follow(makeRoom());
    unmount();
    await settle(10);
    expect(requests.at(-1)).toMatchObject({ method: "DELETE", path: "/api/rooms/K7QWX2MP/members/ben" });
  });
});

describe("the host", () => {
  const hosted = (change: Partial<Room> = {}) => makeRoom({ member_id: "ann", ...change });

  it("starts a room where it is", async () => {
    server = hosted({ members: [ann] });
    const { result } = await follow(null);
    await act(() => result.current.follower.start());
    expect(requests[0]).toMatchObject({ path: "/api/rooms", body: { item_id: 7, position_ms: 600_000, playing: true } });
    expect(result.current.isHost).toBe(true);
    expect(codes).toEqual(["K7QWX2MP"]);
  });

  it("pauses and plays for everyone", async () => {
    await follow(hosted());
    server = hosted({ playing: false });
    video.pause();
    await settle();
    expect(sent("command")).toEqual([{ command: "pause", position_ms: 600_000 }]);
    expect(video.paused).toBe(true);
    server = hosted();
    void video.play();
    await settle();
    expect(sent("command").at(-1)).toMatchObject({ command: "play" });
  });

  it("sends one seek for several in a row", async () => {
    const { result } = await follow(hosted());
    for (const at of [610, 620, 630]) {
      video.currentTime = at;
      result.current.follower.sought();
      await settle(100);
    }
    server = hosted({ position_ms: 630_000, revision: 1 });
    await settle(300);
    expect(sent("command")).toEqual([{ command: "seek", position_ms: 630_000 }]);
    expect(video.currentTime).toBe(630);
  });

  it("isn't taken back by a report answered while its command was on the way", async () => {
    await follow(hosted());
    server = hosted({ playing: false });
    video.pause();
    await settle(3_000);
    expect(video.paused).toBe(true);
    expect(sent("command")).toHaveLength(1);
  });

  it("changes what comes after while the room waits for someone", async () => {
    const { result } = await follow(hosted({ waiting: true }));
    expect(video.paused).toBe(true);
    expect(result.current.follower.toggleWaiting()).toBe(true);
    await settle();
    expect(sent("command")).toEqual([{ command: "pause", position_ms: 600_000 }]);
  });
});
