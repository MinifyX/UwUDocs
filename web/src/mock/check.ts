// Fails the type check when the mock and the real API drift apart.
import type * as real from "../api";
import * as mock from "./api";

const same: Omit<typeof real, "ApiError"> = mock;
void same;
