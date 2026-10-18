export class ApiError extends Error {
  status: number;
  code?: string;
  constructor(message: string, status: number, code?: string) {
    super(message);
    this.name = "ApiError";
    this.status = status;
    this.code = code;
  }
}

export async function api<T>(path: string, init?: RequestInit): Promise<T> {
  const response = await fetch(`/api/v1${path}`, {
    ...init,
    headers: { "Content-Type": "application/json", ...init?.headers },
  });
  if (!response.ok) {
    const error = await response.json().catch(() => null);
    const detail = error?.error ?? error;
    throw new ApiError(
      detail?.message ?? `请求失败 · HTTP ${response.status}`,
      response.status,
      detail?.code,
    );
  }
  return response.status === 204 ? (undefined as T) : response.json();
}

export function post<T>(path: string, body: unknown = {}) {
  return api<T>(path, {
    method: "POST",
    body: JSON.stringify(body),
  });
}

export const projectPath = "/projects/local";
export const message = (error: unknown) =>
  error instanceof Error ? error.message : "请求失败";
export const shortId = (id?: string | null) => (id ? id.slice(0, 8) : "—");
export const dateTime = (value?: string | null) =>
  value
    ? new Intl.DateTimeFormat("zh-CN", {
        month: "2-digit",
        day: "2-digit",
        hour: "2-digit",
        minute: "2-digit",
        hour12: false,
      }).format(new Date(value))
    : "—";
export const number = (value: unknown, digits = 0) =>
  typeof value === "number"
    ? new Intl.NumberFormat("zh-CN", { maximumFractionDigits: digits }).format(
        value,
      )
    : "—";
export const percent = (value: unknown) =>
  typeof value === "number" ? `${(value * 100).toFixed(1)}%` : "—";
export const stringify = (value: unknown) => JSON.stringify(value, null, 2);

export function downloadJson(name: string, value: unknown) {
  const url = URL.createObjectURL(
    new Blob([stringify(value)], { type: "application/json" }),
  );
  const link = document.createElement("a");
  link.href = url;
  link.download = name;
  link.click();
  URL.revokeObjectURL(url);
}
