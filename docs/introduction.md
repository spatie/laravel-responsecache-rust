---
title: Introduction
weight: 1
---

Cache HTTP responses using framework middleware and a named cache store. Profiles choose
eligible requests and responses; the default profile separates authenticated users and
replaces CSRF tokens so session-enabled forms can use cached markup. Clear related pages
together after content changes without touching cache entries used for jobs or rate limits.

Install from Git rather than crates.io. Start with [installation](installation-and-setup.md),
then [register routes and invalidation](usage.md). The README's example runs as a doctest.
