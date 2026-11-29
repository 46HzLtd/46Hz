export const meta = {
  name: 'review-changes',
  description: 'Review the uncommitted 46Hz change from three independent angles (correctness, clients and compatibility, privacy and security)',
  whenToUse: 'Before committing a feature or compliance phase. args: { focus?: string (what the change is), lenses?: [{key, prompt}] }',
  phases: [{ title: 'Review', detail: 'independent read-only reviewers, one per lens' }],
}

// args.focus: one paragraph saying what the change does (files, intent). Optional but makes the review much better.
// args.lenses: replace the default lenses with your own [{ key, prompt }].
const focus = (args && args.focus) || 'Read `git diff` and `git status` to learn what changed and why.'

const SCHEMA = {
  type: 'object',
  properties: {
    findings: {
      type: 'array',
      items: {
        type: 'object',
        properties: {
          severity: { type: 'string', enum: ['blocker', 'should-fix', 'nit'] },
          file: { type: 'string' },
          line: { type: 'integer' },
          problem: { type: 'string' },
          evidence: { type: 'string', description: 'A concrete scenario or code path that proves it' },
          fix: { type: 'string' },
        },
        required: ['severity', 'file', 'problem', 'evidence', 'fix'],
      },
    },
    checked_ok: { type: 'array', items: { type: 'string' } },
  },
  required: ['findings', 'checked_ok'],
}

const COMMON = `You are reviewing an UNCOMMITTED change in this git repository (your working directory). Read-only: do NOT edit files, do NOT run cargo, npm, node or dotnet (gates may be running and own the build directories), do NOT commit. Use Read/Grep/Glob and PowerShell for git only. Read the 46hz-windows-shell skill (.agents/skills) if you need the shell; on Windows do not use Git Bash (it may not fork).
Keep .agents/progress/review-<your lens>.md updated (current step, last finding, next step) while you work.
What the change is: ${focus}
Report only real problems with concrete evidence (file:line and a scenario). List what you checked and found fine in checked_ok.`

const LENSES = (args && args.lenses) || [
  { key: 'correctness', prompt: 'Your lens: correctness of the server side and the data. Migrations on both engines, transactions and races, error paths, panics, every changed SQL query, tests that would pass even if the code were wrong (try mutating the code mentally), and AGENTS.md section 2 invariants.' },
  { key: 'clients', prompt: 'Your lens: the clients and compatibility. Web (React 19 forms, static export, RSC boundary, locale keys), MAUI and WinUI (view models, XAML bindings, 44x44 targets, older and newer servers: optional response properties, open enums, strict requests), the regenerated contracts, and the verify scripts.' },
  { key: 'privacy', prompt: 'Your lens: privacy, security and compliance. Secrets in logs, URLs, storage or responses; network addresses outside the origin seal; authentication and authorization paths; rate limits and lockouts; what staff can see; injection; the release notes and docs exposing proprietary business, monetization or unpublished trademark details; anything the privacy policy must now mention (report it).' },
]

phase('Review')
const results = await parallel(LENSES.map(l => () =>
  agent(`${COMMON}\n\n${l.prompt}`, { label: `review:${l.key}`, phase: 'Review', schema: SCHEMA })
    .then(r => ({ lens: l.key, ...r }))))
return results.filter(Boolean)
