import { invokeTauriRequired } from "./runtime.ts";

export interface DiagnosticBundleResult {
  path: string;
  byteCount: number;
}

/** Export a local-only diagnostic ZIP; the backend never uploads it. */
export async function exportDiagnosticBundle(path: string): Promise<DiagnosticBundleResult> {
  return invokeTauriRequired<DiagnosticBundleResult>(
    "export_diagnostic_bundle",
    { path },
    "Diagnostic bundles are only available in the desktop app",
  );
}
