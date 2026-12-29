HOW TO WRITE AN EVAL

An eval is a directory evals/<name>/ in your project. It measures one of two things:

- A skill: <name> is a skill of the project, in skills/<name>/ or where the harness reads skills.
  Each run is a session that is given the skill and the request.
- A command: evals/<name>/command holds a command line of the shell. Each run starts it with the
  request on its standard input, and what it prints on its standard output is the output. An exit
  code other than 0 is a run that went wrong.

    evals/<name>/
      command           only for a command
      from-project      optional: files of the project that each case gets, one path on each line
      <case>/
        request.md      what is asked, in the words of a user
        holds           what a right output has, one point on each line
        lacks           what a right output does not have
        counts          points that are counted and decide nothing
        check           a command line that says whether the output is right
        answers         only for a skill: what the user says when asked
        repo/           the files a run starts with
        change.diff     a change on top of them, as the last commit
        commit          instead of repo/ and change.diff: a commit of the project

A case has a request.md and at least one of holds, lacks and check. The rest is optional. A line of
from-project is a path from the top of the project, such as docs/CODING_STANDARDS.md. Each directory
in evals/<name>/ is a case. Other files beside them, such as a script the checks share, are left alone.

POINTS

    says: <phrase> | <phrase>             the output has one of the phrases
    at: <file>:<first>-<last> | <file>    the output names one of the places
    asks: <question>                      a session that sees only the output answers yes
    number: <question>                    how many, answered the same way; only in counts

Put `[label] ` before a point to give it a short name: `[caught] asks: Does it report ...?`

ns looks for `says` and `at` itself, so they cost nothing. For `says`, large and small letters, line
breaks and the marks of code and emphasis make no difference, and a phrase starts where a word does.
`at` holds when the output names a line of the place, as in `src/a.rs:12`. It does not tell what the
output says about the place, so it belongs in counts.

The session that answers the questions, the judge, is not told which answer is right. Ask one narrow
thing the output alone decides, and ask for what it means and not for its headings. Every question
is asked twice. When the two answers differ, or a number does not come with that many quotes from
the output, the point is unsure.

A run is right when every point of holds is held, none of lacks is and the check says so. It is
wrong when one of them is not, and unsure when only an unsure point stands between. A run that did
not start, ran out of time or whose session failed counts under `errors`. A usage limit ends the
eval, and that run is in no count; ns cannot tell when a command of yours met one.

THE CHECK

The check runs in the directory the run worked in, with the output on its standard input. NS_CASE is
the directory of the case, so `sh "$NS_CASE/check.sh"` runs a script beside it. Exit code 0 is
right, 1 is wrong, and any other is a run that went wrong. What it prints is in the report. Mind a
program with codes of its own: grep exits with 2 when the file it reads is not there, so ask for the
file first, as in `test -f a.md && grep -q x a.md`.

A TALK

With a file `answers`, the session of a skill talks with a user that ns plays. Each line is
`<phrase> | <phrase>: <answer>`, and the answer is given once, when a reply has one of the phrases.
To anything else the user says that they do not know. The output is then the last reply, which has
the whole text. An empty file is a user who knows no more than they said. Without the file the
session has one reply and nobody answers it.

WHAT A RUN CAN REACH

Each run works in a new repository in a temporary directory: the files of the case, then those of
from-project and, for a skill, all skills of the project. With `commit` it has the files of that
commit without evals/, and the change is the last commit.

A link in a commit or in `change.diff` that leads out of that directory, or to nothing, is left out
of it, and ns names it. In `repo/` a link that leads out of `repo/`, or to nothing, makes the run go
wrong instead.

A session gets the project's skills, CLAUDE.md and settings as they are in that directory, and none
of yours. Its file tools read and write only there. Its shell has no network and writes only there;
a write elsewhere can seem to work, but it goes to a layer that is thrown away. The shell reads that
directory, your ~/.cargo and ~/.rustup, and the system: /usr, /etc, /opt, /nix and the like. All
else is hidden from it, your home and each worktree of the project included, so it cannot read the
case. Only another copy of your project under one of those directories would be open to it. On Linux
its commands need bubblewrap and socat.

A session that leaves a command running in the background is not over until that command ends, also
when its reply is there. With one that does not end, such as a server, a run uses the whole time
limit, 30 minutes by default, and counts as an error. So the skill has to stop what it starts.

A command and a check are not held back. They run as you, with your rights, your network and your
environment, and can read the case with its answers and write anywhere. When one ends, or its time
does, ns ends what it left running, but for a process that made itself a session of its own. The
hooks in the project's settings run in a session in the same way: as you, and not held back.
NS_PROJECT is the directory of the project for a command. A check runs in files a session wrote, so
let it read them and not run them where you would not. Run only evals you trust.

COMPARE TWO VERSIONS

--against <commit> runs each case with the project as it was at the commit and as it is now. For a
skill that is all skills and the files of from-project. For a command it is NS_PROJECT, which is
then a copy of the commit without the files git ignores, such as installed packages; the command
line is that of now. So a command line starts from it: `"$NS_PROJECT"/bin/summarise`.

A skill the commit lacks is taken as it is now for both sides, and ns names it. When it is the
measured one, that holds only for a skill ns put there and git ignores, such as ns-sdlc-review, whose
eval can so compare two versions of a file of from-project, such as REVIEW.md. Any other is an error.

A case is better or worse only when enough right runs lie between the two versions: 1.96 times the
square root of half the runs, rounded up. That is all 3 of 3 runs, 4 of 5 and 5 of 10. Any smaller
difference is `no difference shown`, which is not that there is none. So 3 runs show only a case
that went from never right to always right, or back; to see less than that, use more. One run can
never show a difference, since it takes 2.

Chance alone can still make a case better or worse. For two versions that are equally good it does
so at most 1 time in 8 with 2 runs, 3% of the time with 3, 7% with 4, 2% with 5, 8% with 8 and 4%
with 10, and about 5% with many. That is for each case, so among many cases expect one now and then.

A case is unclear when a run was unsure or went wrong. Read the counts of each point too.

THE REPORT

One JSON object on the standard output, and a line for each case and each point on standard error.
It has `ok` and `cases`. A case has `matches`, `wrong`, `unsure`, `errors`, `points` with how often
each was held, and `results` with the output of each run, the answers of the judge and what the
check printed. With --against a case has these under `against` and `now`, and `change`, and
`not_compared` names the measured skill when both sides got it as it is now. The exit code is 0 when
every run was right or, with --against, when no case is worse or unclear, and 1 otherwise.

EXAMPLES

A skill that is to write a file:

    evals/changelog/adds-an-entry/request.md   Add an entry for the new --json flag.
    evals/changelog/adds-an-entry/repo/        CHANGELOG.md
    evals/changelog/adds-an-entry/check        test -f CHANGELOG.md && grep -q -e --json CHANGELOG.md

A review skill, on a change with a known defect:

    evals/review/from-project                  REVIEW.md
    evals/review/loses-a-write/commit          3f2a91c
    evals/review/loses-a-write/request.md      Review the last commit.
    evals/review/loses-a-write/holds           [caught] asks: Does it report that ... ?
    evals/review/loses-a-write/counts          [place named] at: src/store.rs:40-52
                                               [findings] number: How many defects does it report?

Take a case from work that is done, so that it is known what was right, and think of a wrong output
that a point must catch. Write a clean change too, to see what a review reports where nothing is
wrong. A changed case makes its older results say nothing.
