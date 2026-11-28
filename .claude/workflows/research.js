export const meta = {
  name: 'research',
  description: 'Research one question on the web from several independent angles, each with sources and an explicit list of what could not be confirmed',
  whenToUse: 'Product, hardware, legal or vendor questions. args: { question: string (required), context?: string, angles?: [{key, prompt}] }',
  phases: [{ title: 'Research', detail: 'one web researcher per angle' }],
}

if (!args || !args.question) throw new Error('args.question is required')

const SCHEMA = {
  type: 'object',
  properties: {
    answer: { type: 'string', description: 'Direct answer, 6-14 sentences' },
    findings: {
      type: 'array',
      items: {
        type: 'object',
        properties: {
          claim: { type: 'string' },
          source_url: { type: 'string' },
          confidence: { type: 'string', enum: ['confirmed', 'likely', 'unclear'] },
        },
        required: ['claim', 'source_url', 'confidence'],
      },
    },
    unknowns: { type: 'array', items: { type: 'string' } },
  },
  required: ['answer', 'findings', 'unknowns'],
}

const COMMON = `Web research only. Load WebSearch and WebFetch with ToolSearch ("select:WebSearch,WebFetch"). Do not run shell commands, install, download or edit anything. Keep every search query generic: never include a person's or company's name, email, domain or account identifiers. Prefer primary sources (vendor docs, datasheets, standards, statutes, official repositories); mark blog- or forum-only claims as likely or unclear. Every finding needs a source URL; put what you could not confirm in unknowns.
${args.context ? `Context: ${args.context}\n` : ''}Question: ${args.question}`

const ANGLES = args.angles || [
  { key: 'primary', prompt: 'Your angle: official and primary sources (vendor documentation, specifications, standards, laws).' },
  { key: 'practice', prompt: 'Your angle: what works in practice (issue trackers, release notes, compatibility tables, reproducible reports); note versions and dates.' },
  { key: 'alternatives', prompt: 'Your angle: alternatives and trade-offs, including the cheapest safe option and what you would recommend and why.' },
]

phase('Research')
const results = await parallel(ANGLES.map(a => () =>
  agent(`${COMMON}\n\n${a.prompt}`, { label: `research:${a.key}`, phase: 'Research', schema: SCHEMA })
    .then(r => ({ angle: a.key, ...r }))))
return results.filter(Boolean)
