# Track one release decision

A useful first spec answers a question you will ask at release time. For example, can the reader open an article on a phone without horizontal scrolling?

## Create a practice project

From an empty project directory, start a separately versioned spec. Use your own name as the owner.

```sh
specpnt init --git --owner Alex
specpnt area add READ --title "Reading"
specpnt milestone set M0 --title "First article" --status current
specpnt req add READ "An article fits a 320 pixel viewport without horizontal page scrolling." --milestone M0
specpnt overview
```

The new requirement has a permanent ID. In a fresh area it is `READ-001`. Use the ID in commits so a future reviewer can find the reason for a change.

## Review before closing

```sh
specpnt show READ-001
specpnt check
specpnt status
```

Review the proposed behavior with the owner. Run a browser check at 320 pixels, including a page with a wide table. Record the viewport, result and commit when marking the requirement built. A consistency check alone cannot prove layout behavior.

## Work with an agent

Start with [agent access](agents.md). Give a reviewer the smallest useful view and reserve acceptance for the owner. Use [storage and recovery](storage.md) to understand what travels with the spec repository.
