---
# MADR 4 template, adapted. Template license: MIT OR CC0-1.0 (adr.github.io/madr).
status: "proposed"            # proposed | accepted | rejected | deprecated | superseded by ADR-NNNN
date: YYYY-MM-DD
decision-makers: []
consulted: []
informed: []
---

# {Short title: the problem and the chosen solution}

## Context and Problem Statement

{2–5 sentences. What forces this decision now? Link the issue or report
section that raised it.}

## Decision Drivers

- {driver 1, e.g. privacy invariant, license, CPU budget, platform constraint}
- {driver 2}

## Considered Options

1. {Option 1}
2. {Option 2}
3. {Option 3}

## Decision Outcome

Chosen option: "{Option N}", because {one-sentence justification}.

### Consequences

- Good, because {...}
- Bad, because {...}
- License consequence: {none | adds X license text to THIRD_PARTY | forbids bundling Y}

### Confirmation

{How we will know the decision is implemented and still holds: a test, a
CI check, a cargo-deny rule, a benchmark budget.}

## Pros and Cons of the Options

### {Option 1}

- Good, because {...}
- Bad, because {...}

### {Option 2}

- Good, because {...}
- Bad, because {...}

## More Information

{Links to `reports/*.md` headings, research notes, upstream docs, prior ADRs.}
