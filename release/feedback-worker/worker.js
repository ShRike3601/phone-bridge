/**
 * Phone Bridge Link — Feedback Intake Worker (Cloudflare Workers, zero dependencies).
 *
 * Receives explicit, user-submitted Bug Reports / Feature Requests / Suggestions from the
 * Windows app and files them into GitHub Issues labeled `user-feedback` + `needs-review`.
 * Nothing is ever auto-implemented — the maintainer reviews every ticket first.
 */

const ALLOWED_KINDS = new Map([
  ["bug", "bug"],
  ["feature-request", "enhancement"],
  ["suggestion", "suggestion"],
]);

function cleanText(v, max) {
  return String(v || "")
    .replace(/[\u0000-\u0008\u000b\u000c\u000e-\u001f\u007f]/g, "")
    .trim()
    .slice(0, max);
}

export default {
  async fetch(request, env) {
    if (request.method !== "POST") {
      return new Response("Method Not Allowed", { status: 405 });
    }
    const len = Number(request.headers.get("content-length") || 0);
    if (len > 12_000) {
      return Response.json({ error: "Payload too large" }, { status: 413 });
    }

    let data;
    try {
      data = await request.json();
    } catch {
      return Response.json({ error: "Invalid JSON" }, { status: 400 });
    }

    const kind = ALLOWED_KINDS.has(data.kind) ? data.kind : "suggestion";
    const kindLabel = ALLOWED_KINDS.get(kind);
    const title = cleanText(data.title, 120) || `[${kind}] User feedback`;
    const message = cleanText(data.message, 4000);
    const email = cleanText(data.email, 120);

    if (message.length < 8) {
      return Response.json({ error: "Message too short" }, { status: 400 });
    }

    const lines = [
      `**Type:** \`${kind}\``,
      email ? `**Reply contact (optional):** ${email}` : `**Reply contact:** Anonymous`,
      "",
      "### Details",
      message,
    ];

    if (data.diagnostics && typeof data.diagnostics === "object") {
      const d = data.diagnostics;
      lines.push(
        "",
        "### Diagnostics (user-opted in)",
        `- App version: \`${cleanText(d.appVersion, 24)}\``,
        `- Build: \`${d.packaged ? "Microsoft Store" : "Direct"}\``,
        `- Arch: \`${cleanText(d.osArch, 16)}\``,
        `- Link: \`${cleanText(d.link, 24)}\``,
        `- Android version: \`${cleanText(d.androidVersion, 24) || "unknown"}\``
      );
    }

    lines.push("", "---", "_Submitted via Phone Bridge Link in-app feedback. Status: awaiting manual review._");

    const repo = env.GITHUB_REPO || "ShRike3601/phone-bridge";
    const ghRes = await fetch(`https://api.github.com/repos/${repo}/issues`, {
      method: "POST",
      headers: {
        Authorization: `Bearer ${env.GITHUB_TOKEN}`,
        Accept: "application/vnd.github+json",
        "User-Agent": "PhoneBridgeLink-FeedbackWorker",
        "Content-Type": "application/json",
      },
      body: JSON.stringify({
        title: `[${kind}] ${title}`,
        body: lines.join("\n"),
        labels: ["user-feedback", "needs-review", kindLabel],
      }),
    });

    if (!ghRes.ok) {
      return Response.json({ error: "Could not file ticket" }, { status: 502 });
    }

    const issue = await ghRes.json();
    return Response.json({ ok: true, ticket: `#${issue.number}` });
  },
};
