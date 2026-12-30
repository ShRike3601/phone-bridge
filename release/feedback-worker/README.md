# Phone Bridge Link — Feedback Worker Setup (3 minutes, free tier)

This tiny Cloudflare Worker receives **explicit, user-submitted** Bug Reports, Feature Requests,
and Suggestions from the **Phone Bridge Link** Windows app and creates a GitHub Issue labeled
`user-feedback` + `needs-review` on your repository.

- **No browser redirect** — users submit directly inside the app.
- **No secret inside the `.exe`** — your GitHub token stays strictly in Cloudflare Worker secrets.
- **No auto-implementation** — every ticket lands in `needs-review` until you review and approve it.
- **Zero telemetry** — nothing is ever sent unless the user clicks **Send**.

## Deploy steps

1. Create a fine-grained GitHub token at <https://github.com/settings/tokens?type=beta>:
   - Repository access: **Only select repositories** → `ShRike3601/phone-bridge`
   - Permissions: **Issues → Read and write** (nothing else)
2. Deploy with Wrangler (free Cloudflare account):
   ```powershell
   cd release\feedback-worker
   npx wrangler login
   npx wrangler secret put GITHUB_TOKEN   # paste the token above
   npx wrangler deploy
   ```
3. Copy the printed `https://phone-bridge-feedback.<you>.workers.dev` URL into:
   - `DEFAULT_ENDPOINT` in `laptop/src/feedback.rs` (for Store releases), **or**
   - `%APPDATA%\phone-bridge\feedback-url.txt` (to test locally right away).
4. Whenever you want to triage, open GitHub Issues filtered by `label:needs-review` (or ask your assistant to review the open `user-feedback` issues — nothing is implemented until you approve it).
