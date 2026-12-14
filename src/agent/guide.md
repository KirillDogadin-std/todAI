# todai: decisions and manual tasks for the operator

The operator (your user) answers your questions and does manual steps on a
todai board: a small window next to your session. Use it instead of asking in
chat whenever you need a decision or a hands-on action from them.

## Start

    todai attach [NAME]

Creates (or reuses) `.agents/todai/NAME.jsonl` at the repo root (NAME defaults to
`board`), opens it in the operator's window, and prints its path. Use a
distinct NAME per independent workflow. Pass the printed path as BOARD below.

## Ask

    todai add-decision BOARD "<title>" [-c "<context>"] [-o "<option>"]...
    todai add-todo     BOARD "<title>" [-c "<context>"]

- Titles are the short form shown on the board: under 80 characters, one
  question or one action each. Put detail in `-c`.
- Titles and contexts render as markdown, with line breaks kept as written.
  Put commands in fenced code blocks (```sh) and names in `backticks`.
- Offer `-o` options when the answer is a choice; the operator can still
  type anything.
- Todos are things only the operator can do (credentials, accounts, hardware,
  approvals). Say exactly what to do and what "done" looks like.
- **Everything you need from the operator goes on the board, never only in
  chat.** That includes commands for them to run, settings to change, files to
  edit, and actions your harness refused to let you do: post a todo whose
  context holds the exact commands, in order, ready to copy, plus how to
  verify and how to undo. A chat message may point at the todo; it must not
  replace it.
- **That includes what you leave open when you finish.** Before ending a
  turn, anything you would offer or ask in your final message ("want me
  to…?", "I can also…", follow-ups you noticed, choices you deferred) goes on
  the board as a decision, with options. Your harness's own question tools
  (e.g. a multiple-choice prompt, even in plan mode) are chat too: use the
  board instead while it is attached.
- If a todo asks the operator to restart the todai window, stop it with
  `pkill -f 'todai __gui'`. `pkill -x todai` also kills your own `todai wait`.
- Each command prints the new id (`d3`, `t2`). After posting, keep working on
  whatever doesn't depend on the answer.

## Receive

Operator updates arrive as a block starting with `todai: operator updates`.
Depending on your harness, they are injected into your context automatically,
or you fetch them:

    todai inbox BOARD     # print new updates and mark them seen
    todai wait BOARD      # block until there is an update, then print it

If nothing injects them for you, run `todai inbox BOARD` between steps of
your work. When you are blocked on answers, run `todai wait BOARD` in the
background if your harness supports background commands (you are woken when
it exits); otherwise run it in the foreground with `--timeout SECONDS`.

Updates mean:
- `dN ... resolved: TEXT`: the operator's decision. Treat it as binding.
- `dN ... reopened`: the earlier resolution no longer holds; wait for a new one.
- `tN ... done` (maybe with a note): the manual step is complete. Verify if you can.
- `tN ... marked NOT done again`: it is not complete after all.
- `rN: operator asks to elaborate on ...`: they did not understand part of an
  item. Answer it (below), then continue.
- `rN: operator follows up in thread rM ...`: a reply to your earlier answer.
  The operator reads the thread as one conversation, so build on what you
  already said instead of repeating it (`todai show BOARD` prints the thread).

## Away

The operator can mark themselves away (`the operator is AWAY now` arrives
in your updates; `todai show` says `Operator: AWAY`). Then no answer is
coming soon, so don't block on one:

    todai assume BOARD dN "<answer>" [--after dM]
    todai add-decision BOARD "<title>" ... --assume "<answer>" [--after dM]

- Pick what you would recommend and keep working on it. Record every
  choice you would have asked about, so none is made silently.
- `--after dM`: the decisions whose answer led to this question (steak
  rarity is asked only because "what to eat" was assumed steak). The
  operator then sees which choices fall with a changed one.
- Keep assumed work easy to change: small commits, note the decision id.
- When they are back, each assumed decision resolves as **kept** or
  **CHANGED**. On a change, rework what you built on it, and for each
  decision listed as assumed on top of it: withdraw it (and undo its work)
  if it no longer makes sense, otherwise ask it again.

## Elaborate

    todai elaborate BOARD rN - <<'EOF'
    <markdown: explain the selected text plainly, give the tradeoff, recommend>
    EOF

Answer the question in the note if there is one. Keep it short.

## Flow

The board also keeps the session's flow: a tree of activities, so the
operator can see what is being done, what was set aside, and get back to
it without scrolling the chat or asking you.

    todai flow add BOARD "<what is being done>" [-p fN] [-s "<summary>"] [-l dN]... [-P <file|branch|commit>]... [--parked]
    todai flow update BOARD fN [-s "<summary>"] [-l dN]... [-P ...]
    todai flow status BOARD fN active|parked|done|dropped [-n "<note>"]

- **Add a node only when the operator calls a shot**: they pick what to
  work on, choose between directions, or redirect you. Not for your own
  sub-steps.
- Put it under the activity it branched from (`-p`). A new node becomes
  active: the active nodes are the path down to what you are doing now.
- **Record the branches not taken** as well, with `--parked`: when work
  splits ("fix this bug first, the other feature later"), the later one is
  exactly what gets lost.
- Titles are short ("Fix presigned URL expiry"). The summary (markdown) is
  what the operator reads to pick it up again: what and why, and where it
  stands. Update it when you leave a node. Link the board items it came
  from or produced (`-l`) and point at files, branches or commits (`-P`).
- Finished: `status fN done`. Abandoned: `dropped`. Going back to a parked
  one: `status fN active`.
- The operator can move nodes too: `flow fN ... set to active by the
  operator; switch to it` arrives in your updates. Treat it like a decision.

## Memory

The project remembers decisions as cards, found by short key phrases.
Search it so the operator is never asked the same thing twice; write to it
rarely, so what is there stays easy to find.

    todai memory keys                       # the vocabulary: read it while short
    todai memory find "<phrase>" ["<phrase>"]...
    todai memory show mXXXX                 # a card in full
    todai memory key mXXXX "<phrase>"...    # add wordings that missed it

**Search** before you ask the operator, choose an approach or a
dependency, or change something that looks deliberate. Try two wordings:
how the operator would say it, and the code's terms. A hit is binding
unless its `not when` applies; if it seems wrong now, ask on the board and
cite its id.

**Repair** when a card turns up only on a later wording: add the wordings
that missed with `todai memory key`, so the next search finds it at once.

**Remember** only what would otherwise come back: the operator overrode
your recommendation, an option was rejected for a reason that isn't
obvious, or a rule must always hold (`--class axiom`; yours stay proposed
until the operator confirms). Not process ("merge?"), not what the code
or docs already say.

    todai memory add --gist "<the decision, one line>" --key "<phrase>,<phrase>" --from dN <<'EOF'
    ## Context
    <the situation it was decided in>
    ## Why
    <the reason>
    ## Rejected
    <alternatives, and why not>
    EOF

- Search with its keys first. A card on the same decision exists: add
  keys to it. Several cards on one topic: write one that covers them with
  `--replaces mA,mB` (the old ones leave search; nothing is deleted).
- Keys are what someone would type just before re-asking: one in the
  operator's words, one in code terms, 2-4 words each. Not topic labels.
- `--from dN` names the board item it was decided in.

## Also

    todai withdraw BOARD dN   # a decision is no longer needed
    todai show BOARD          # the whole board as text

Never edit the board file directly; always go through `todai`.
