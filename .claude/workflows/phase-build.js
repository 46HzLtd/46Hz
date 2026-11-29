export const meta = {
  name: 'phase-build',
  description: 'Build a 46Hz feature from a written spec: the Rust side and contracts first, then web, native and scripts/docs in parallel on separate files',
  whenToUse: 'After a spec exists (often from map-change). args: { spec: string (required: absolute path of the spec), maps?: string (path or glob of layer maps), stage2?: ["web","native","scripts"] }',
  phases: [
    { title: 'Server', detail: 'core, storage, server, contracts, shared locale keys' },
    { title: 'Clients', detail: 'web, native and scripts/docs in parallel' },
  ],
}

if (!args || !args.spec) throw new Error('args.spec is required: the absolute path of the spec file')

const REPORT = {
  type: 'object',
  properties: {
    done: { type: 'string' },
    files: { type: 'array', items: { type: 'string' } },
    gates: { type: 'array', items: { type: 'object', properties: { command: { type: 'string' }, result: { type: 'string' } }, required: ['command', 'result'] } },
    deviations: { type: 'array', items: { type: 'string' } },
    open: { type: 'array', items: { type: 'string' } },
  },
  required: ['done', 'files', 'gates', 'deviations', 'open'],
}

const RULES = `You are implementing part of a change in this repository (your working directory; find out which platform you are on before your first command: docs/development.md says what each one can build).
Read first: the spec ${args.spec} (authoritative)${args.maps ? ` and the layer maps ${args.maps}` : ''}, the skills in .agents/skills that fit your work (46hz-windows-shell before your first command; 46hz-add-migration, 46hz-add-api-route, 46hz-add-locale-key), and AGENTS.md (you get it automatically).
Hard rules: read AGENTS.local.md if it exists and load what it says before cargo/node/npm/dotnet (the machine's own set-up); on Windows never the Bash tool (Git Bash may not fork); absolute paths for [IO.File]; PostgreSQL tests with HZ_TEST_DATABASE_URL; do NOT commit, push, stash, reset or checkout; text only in shared/locales; never edit GENERATED files (regenerate them); never log or put in a URL a secret; explicitly analyze and fix failing gates and report what you could not fix; a gate this platform cannot run is reported as not run, never worked around.
Keep .agents/progress/<your label>.md updated: current step, last result, next step, blocker; rewrite it at each step and at least every 10 minutes.`

const STAGE1 = `${RULES}

YOUR PART (stage 1, alone in the tree, label build-server): the Rust side and the shared contract as the spec describes (hz-core, hz-storage with migrations for both engines and the TestStorage implementation, hz-server, and any other crate the spec names: hz-ai, hz-scheduler, hz-indexer, hz-platform, hz-seal, hz-unseal; their tests), the shared locale keys the spec lists (error codes, settings, native keys), then npm run contracts. Do not edit apps/web, apps/native or scripts: stage 2 adapts them to the regenerated contracts.
Gates: cargo fmt --all --check; both cargo clippy runs with -D warnings; cargo test --workspace with HZ_TEST_DATABASE_URL; npm run codegen:check; npm run test:contracts. End your report with the exact request/response shapes and error codes of every new or changed route.`

const CLIENT = `${RULES}

Stage 1 (Rust and contracts) is DONE; its report follows. Rely on the real code and the regenerated contracts over the spec when they differ. Other agents edit other files at the same time: edit ONLY the files your part owns, and run only your part's gates.

STAGE 1 REPORT:
`

const PARTS = {
  web: 'YOUR PART (label build-web): apps/web/** and scripts/verify_web.ts. You are the only stage-2 agent that edits shared/locales and runs npm run codegen. Gates: npm run lint, test:web, build:web, build:web:export, codegen:check, verify:web (once, at the end).',
  native: 'YOUR PART (label build-native): apps/native/core/**, apps/native/maui/**, apps/native/winui/**, apps/native/mgr/**, apps/native/unseal/**, apps/native/tests/**. Do not edit shared/locales or run codegen (the keys you need must already exist; report missing ones). Gates: npm run test:native and dotnet test apps/native/tests -c Release; dotnet build apps/native/Hz46.Maui.sln -c Release; on Windows only, the WinUI, manager and key-PC Release builds for ARM64 and x64 (-nr:false).',
  scripts: 'YOUR PART (label build-scripts): scripts/verify_backend.ts, verify_maui.ts, verify_winui.ts, verify_mgr.ts, scripts/*.test.ts, start.ts, compose.yaml, .env.example, hz-server.env.example, deploy/**, README.md and README.zh-CN.md (change them together), docs/**, .github/release-notes/*. Not verify_web.ts, apps/**, crates/** or shared/locales. Gates: npm run test:scripts, test:launcher, verify:backend (once, at the end).',
}
const stage2 = args.stage2 || ['web', 'native', 'scripts']

phase('Server')
const s1 = await agent(STAGE1, { label: 'build:server', phase: 'Server', schema: REPORT })
if (!s1) return { error: 'stage 1 failed' }
const s1text = JSON.stringify(s1, null, 1)

phase('Clients')
const clients = await parallel(stage2.map(key => () =>
  agent(`${CLIENT}${s1text}\n\n${PARTS[key]}`, { label: `build:${key}`, phase: 'Clients', schema: REPORT })
    .then(r => ({ part: key, ...r }))))
return { server: s1, clients: clients.filter(Boolean) }
