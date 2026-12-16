export const PROSPECT_TEMPLATE = `# [Prospect name]

## Context
What they do, size, region, why they are looking now.

## Attendees
- [Name], [role]: what they care about
- [Name], [role]: what they care about

## Current tools
CRM, support tools, SSO, data warehouse...

## Pain points
- ...

## Goals and success criteria
What a win looks like for them, with numbers if you have them.

## Deal stage and next steps
Where we are, who decides, timeline.

## Watch-outs
Competitors in the deal, sensitive topics, past issues.
`;

export const COMPANY_TEMPLATE = `# [Company name]

## In one sentence
What the product does and for whom.

## Product
### Feature A
What it does, who it's for, known limitations.

## Integrations
Connected tools, method (API, native connector...), limitations.

## Security and compliance
Hosting, certifications, encryption, SSO.

## Pricing
Plans, what's included, discount rules (if shareable).

## Common objections
### "It's too expensive"
Recommended answer.

## Competitors
### Competitor X
How we differ, when they win, when we win.

## Case studies
Client, problem, measurable result.
`;

/** A battlecards file: every heading is a card that pops up when its name or a trigger word is said. */
export const BATTLECARD_TEMPLATE = `# Battlecards

## [Competitor name]
Triggers: [other names people use], [their product names]
- Where they are strong: [one line]
- Where we win: [one line, with a proof point]
- Trap to avoid: [what not to claim]
- Question to ask: [a question that shows our strength]

## Too expensive
Triggers: price is too high, budget is tight, cheaper
- Ask what the problem costs them today.
- Offer: [a smaller start, a pilot]

## We already have a tool for this
Triggers: we already use, happy with
- Ask what they would change about it.
- Where we add value next to it: [one line]
`;
