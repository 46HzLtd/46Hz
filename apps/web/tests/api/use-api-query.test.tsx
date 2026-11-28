// @vitest-environment jsdom
import { describe, expect, it, vi } from "vitest";
import React, { StrictMode, act } from "react";
import { createRoot } from "react-dom/client";
import { ApiError } from "@/lib/api/client";
import { useApiQuery, type ApiQueryResult } from "@/lib/api/hooks";

const replace = vi.fn();
vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: vi.fn(), replace, refresh: vi.fn() })
}));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function mount(element: React.ReactElement) {
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  return { root, render: (next: React.ReactElement) => act(async () => root.render(next)), initial: element };
}

describe("useApiQuery", () => {
  it("is StrictMode-safe: the aborted first run never wins", async () => {
    const calls: Array<{ signal: AbortSignal; d: ReturnType<typeof deferred<string>> }> = [];
    const fetcher = (signal: AbortSignal) => {
      const d = deferred<string>();
      calls.push({ signal, d });
      return d.promise;
    };
    let latest: ApiQueryResult<string> | null = null;
    function Probe() {
      latest = useApiQuery("k", fetcher);
      return null;
    }
    const { render } = mount(<StrictMode><Probe /></StrictMode>);
    await render(<StrictMode><Probe /></StrictMode>);

    expect(calls.length).toBe(2);
    expect(calls[0].signal.aborted).toBe(true);
    await act(async () => {
      calls[0].d.resolve("stale");
      calls[1].d.resolve("fresh");
    });
    expect(latest!.data).toBe("fresh");
    expect(latest!.loading).toBe(false);
    expect(latest!.error).toBeNull();
  });

  it("resets data when the key changes, skips null keys and refetches on demand", async () => {
    const fetcher = vi.fn(async (signal: AbortSignal) => {
      void signal;
      return `v${fetcher.mock.calls.length}`;
    });
    let latest: ApiQueryResult<string> | null = null;
    function Probe({ id }: { id: string | null }) {
      latest = useApiQuery(id, fetcher);
      return null;
    }
    const { render } = mount(<Probe id="a" />);
    await render(<Probe id="a" />);
    expect(latest!.data).toBe("v1");

    await render(<Probe id={null} />);
    expect(latest!.data).toBeUndefined();
    expect(latest!.loading).toBe(false);
    expect(fetcher).toHaveBeenCalledTimes(1);

    await render(<Probe id="b" />);
    expect(latest!.data).toBe("v2");
    await act(async () => {
      await latest!.refetch();
    });
    expect(latest!.data).toBe("v3");
  });

  it("surfaces errors, and redirects session-ending errors when auth is set", async () => {
    let latest: ApiQueryResult<string> | null = null;
    function Probe({ auth }: { auth?: "user" | "staff" }) {
      latest = useApiQuery<string>("k", async () => {
        throw new ApiError(401, "UNAUTHENTICATED");
      }, { auth });
      return null;
    }
    const first = mount(<Probe />);
    await first.render(<Probe />);
    expect(latest!.error).toBeInstanceOf(ApiError);
    expect(replace).not.toHaveBeenCalled();

    const second = mount(<Probe auth="user" />);
    await second.render(<Probe auth="user" />);
    expect(replace).toHaveBeenCalledWith("/onboarding");
    expect(latest!.error).toBeNull();
  });
});
