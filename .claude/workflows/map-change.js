export const meta = {
  name: 'map-change',
  description: 'Map every place a planned 46Hz change has to touch, one read-only reader per layer, with file:line touchpoints and risks',
  whenToUse: 'Before writing a spec for a cross-layer change. args: { change: string (required: what will change), layers?: [{key, scope}] }',
  phases: [{ title: 'Map', detail: 'one read-only reader per layer' }],
}

if (!args || !args.change) throw new Error('args.change is required: describe the planned change in a paragraph')

const SCHEMA = {
  type: 'object',
  properties: {
    summary: { type: 'string', description: 'How this layer works today, 8-15 sentences' },
    touchpoints: {
      type: 'array',
      items: {
        type: 'object',
        properties: {
          file: { type: 'string' },
          lines: { type: 'string' },
          today: { type: 'string' },
          change: { type: 'string' },
        },
        required: ['file', 'today', 'change'],
      },
    },
    risks: { type: 'array', items: { type: 'string' } },
  },
  required: ['summary', 'touchpoints', 'risks'],
}

const COMMON = `Read-only mapping job in this repository (your working directory). Use Read/Grep/Glob (and PowerShell for git); do NOT edit, build, test or commit. On Windows do not use Git Bash (it may not fork).
Keep .agents/progress/map-<your layer>.md updated (current step, next step) while you work.
The planned change: ${args.change}
Map your layer precisely: every file and line range that must change and how (quote function names, types, routes, locale keys, tests), plus the risks (things that could silently break, mixed client versions, generated files, gates).`

const LAYERS = args.layers || [
  { key: 'server', scope: 'Rust: crates/hz-core, hz-storage (both migration engines, sql/contract.rs, the TestStorage in crates/hz-scheduler/tests/common/mod.rs), hz-server (routes, auth, config, settings, MCP, SSE, CLI), any other crate the change names (hz-ai, hz-scheduler, hz-indexer, hz-platform, hz-seal, hz-unseal), their tests.' },
  { key: 'web-scripts', scope: 'apps/web (views, api client, i18n, static export rules, tests), shared/locales, scripts/verify_*.ts and scripts/*.test.ts, start.ts, compose.yaml, .env.example, hz-server.env.example, README.md and README.zh-CN.md, docs/**, release notes.' },
  { key: 'native', scope: 'apps/native/core (HzApiClient, SessionStore, view models, generated models), the MAUI and WinUI pages and XAML (apps/native/maui, apps/native/winui), the server manager and the key-PC app (apps/native/mgr, apps/native/unseal), apps/native/tests; older and newer servers (shared/openapi/compat-baseline.json).' },
]

phase('Map')
const results = await parallel(LAYERS.map(l => () =>
  agent(`${COMMON}\n\nYour layer: ${l.scope}`, { label: `map:${l.key}`, phase: 'Map', schema: SCHEMA })
    .then(r => ({ layer: l.key, ...r }))))
return results.filter(Boolean)
