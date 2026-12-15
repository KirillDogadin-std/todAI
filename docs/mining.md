# Mining decisions from issues and pull requests

`todai memory mine` fills a project's [decision memory](memory.md)
from its past: it reads issues and pull/merge requests, finds what people
deliberately decided there, and turns it into cards. It is meant to be run
once per project.

It is a Python script (`scripts/mine-decisions.py`) built into `todai`, so
there is nothing more to download. It needs Python 3.9+, a model (`claude`
by default), and the CLI of the project's host, logged in: `gh` or `glab`.

```sh
cd my-project                                   # the clone; host and path come from `origin`
todai memory mine --dry-run                     # threads and rough tokens, no model calls
todai memory mine --range 1-200 --max-tokens 300000
$EDITOR my-project-decisions.md                 # delete or fix cards
todai memory apply my-project-decisions.md      # runs `todai memory add` for each
```

## How it works

1. **Fetch.** Every post of each closed thread, review comments included.
   Bots, system notes, templates and long code blocks are dropped, and so
   are threads where nobody wrote anything.
2. **Extract.** The model reads small batches of threads, most discussed
   first. A decision counts only if someone who could settle it did (a
   maintainer, or a merge), and a reason was given.
3. **Check.** Each decision must quote the post it was made in. A quote
   that isn't really there, word for word, drops the decision.
4. **Merge.** One call over all decisions joins those on the same question,
   keeps the later one where one overturned another, and picks the keys.
5. **Review.** The cards land in a markdown file with their quotes. Nothing
   is stored until you run `apply`, which notes each card's id in the file,
   so running it again adds only what is missing.

"No decisions found" is a normal answer for a batch of fresh bug reports and
small fixes. GitHub Discussions are not read.

The links to the deciding posts are stored in the card's context.

## Options

| | |
|---|---|
| `--repo` | `OWNER/NAME`, `HOST/OWNER/NAME` or a URL, instead of `origin` |
| `--forge github\|gitlab` | what a custom host runs, if it can't be told |
| `--range 10-50,70,100-` | issue and PR/MR numbers |
| `--latest 20` | the newest 20 issues and the newest 20 PRs/MRs, after the other filters |
| `--kind issues\|prs` | only one of the two |
| `--state open\|all` | default `closed`: open threads are rarely settled, and their cards say "May still change" |
| `--since 2026-01-01` | only threads updated since |
| `--max-tokens N` | start no call expected to pass N tokens, input and output |
| `--model NAME` | the model for `claude` (default `sonnet`) |
| `--llm CMD` | any other model: prompt on stdin, JSON on stdout |

`--max-tokens` counts what the model reports, but a call's size is only
known afterwards, so calls already running can pass it by some thousands.
What didn't fit is listed. Run again to continue: threads already read are
kept in `$XDG_STATE_HOME/todai/mine/` and cost nothing.

## Self-hosted GitLab and GitHub Enterprise

```sh
glab auth login --hostname gitlab.example.com        # or: gh auth login --hostname ...
todai memory mine --repo https://gitlab.example.com/group/project
```

A host with `gitlab` in its name is taken as GitLab; for other names, the
CLI that is logged in there decides, or pass `--forge`. GitLab only gives
out comments to a logged-in user, even for public projects.

## What to know before running it

- Thread text, private projects' included, is sent to the model, with
  everything your login can read (confidential issues too).
- Threads are written by strangers. `claude` runs without tools or project
  settings, so a thread can't make it act; a bad card is what the review is
  for. With `--llm`, that is up to your command.
