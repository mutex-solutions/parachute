# For maintainers

- [Releasing](releasing.md): how releases are built, signed and published.
- [Eval set](eval.md): when to run it, how to add a task, and what the failures mean.
- [Diagrams](diagrams.md): the agent loop and the crates, drawn.
- [How Parachute works](https://mutex.solutions/docs/parachute/concepts/how-it-works/) and the [program language](../../crates/parachute-core/SPEC.md)
  explain the core in words.

## Docs

The user docs live in the company site's own repository, as Markdown pages under
`src/content/docs/docs/parachute/`. Change a guide there, not here.

The pages in [docs/reference/](../reference/) are made from this repository's code and the site shows
them under [Reference](https://mutex.solutions/docs/parachute/reference/cli/). After a change to a command, a
setting or an MCP tool:

1. Run `scripts/gen-config-docs.sh` and commit the result. A test fails while a page is stale.
2. After the release, pin the site to its commit: in the site's `product-docs.json` set `ref` under
   `parachute`, then run `npm run fetch-docs -- --update` there.

Text around the key tables in `configuration.md` is written by hand; the script keeps it. Links from
these pages to a guide are full `https://mutex.solutions/docs/parachute/...` addresses, so they work on
GitHub and on the site.
