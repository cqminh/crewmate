import createClient from "openapi-fetch";
import type { components, paths } from "./schema";

// Client sinh từ OpenAPI của server Rust: `npm run gen:api` ở thư mục gốc sau khi đổi API.
export const api = createClient<paths>({ baseUrl: "", credentials: "same-origin" });

export type ApiErrorBody = components["schemas"]["ErrorBody"];

export class ApiError extends Error {
  constructor(
    readonly status: number,
    readonly code: string,
    message: string,
  ) {
    super(message);
  }
}

/** Lấy `data` hoặc ném `ApiError` mang câu tiếng Việt từ server. */
export function unwrap<T>(res: { data?: T; error?: unknown; response: Response }): T {
  if (res.data !== undefined) return res.data;
  const body = res.error as Partial<ApiErrorBody> | undefined;
  throw new ApiError(
    res.response.status,
    body?.error ?? "network",
    body?.message ?? "Không kết nối được server, vui lòng thử lại.",
  );
}
