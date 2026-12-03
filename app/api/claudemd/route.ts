import { NextResponse } from "next/server";
import {
  ClaudeMdEncodingError,
  readScope,
  readAllScopes,
  resolveHierarchy,
  writeScope,
  type ClaudeMdScope,
} from "@/lib/server/claudemd";
import { resolveTrustedCwd } from "@/lib/server/trusted-cwd";
import { formatClaudeMdWriteError } from "@/lib/shared/claudemd-writable";

export const runtime = "nodejs";

const SCOPES: ClaudeMdScope[] = ["user", "project", "project-claude", "local"];

export async function GET(req: Request) {
  const url = new URL(req.url);
  const cwd = await resolveTrustedCwd(url.searchParams.get("cwd"));
  if (!cwd) return NextResponse.json({ error: "unknown cwd" }, { status: 400 });
  const scope = url.searchParams.get("scope") as ClaudeMdScope | null;
  const resolved = url.searchParams.get("resolved") === "1";

  if (resolved) {
    const data = await resolveHierarchy(cwd);
    return NextResponse.json(data);
  }
  if (scope) {
    if (!SCOPES.includes(scope)) return NextResponse.json({ error: "invalid scope" }, { status: 400 });
    const file = await readScope(scope, cwd);
    return NextResponse.json(file);
  }
  const all = await readAllScopes(cwd);
  return NextResponse.json({ cwd, scopes: all });
}

type PutBody = {
  scope: ClaudeMdScope;
  cwd?: string;
  content: string;
};

export async function PUT(req: Request) {
  const body = (await req.json()) as PutBody;
  if (!body?.scope || !SCOPES.includes(body.scope)) {
    return NextResponse.json({ error: "invalid scope" }, { status: 400 });
  }
  if (typeof body.content !== "string") {
    return NextResponse.json({ error: "content required" }, { status: 400 });
  }
  const cwd = await resolveTrustedCwd(body.cwd);
  if (!cwd) return NextResponse.json({ error: "unknown cwd" }, { status: 400 });
  try {
    const { path } = await writeScope(body.scope, cwd, body.content);
    return NextResponse.json({ ok: true, path });
  } catch (err) {
    // CC 2.1.335 parity — the file is in an encoding we'd have to convert to
    // save (Windows-1252, UTF-16BE, …): refuse, leaving it untouched.
    if (err instanceof ClaudeMdEncodingError) {
      return NextResponse.json({ error: err.message, encoding: "unsupported" }, { status: 409 });
    }
    // EACCES / EROFS / … — name the file and errno so the Memory page can
    // keep the draft and say why (CC 2.1.326 parity), instead of a bare 500.
    return NextResponse.json({ error: formatClaudeMdWriteError(err) }, { status: 500 });
  }
}
