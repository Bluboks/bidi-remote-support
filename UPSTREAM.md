# RustDesk upstream and Bid-i changes

- Upstream [RustDesk 1.5.4](https://github.com/rustdesk/rustdesk/tree/244a2dc3e66453747902824b618f5a73dfd17d80), commit `244a2dc3e66453747902824b618f5a73dfd17d80`.
- Submodule [hbb_common](https://github.com/rustdesk/hbb_common/tree/4aa4ed26519b15ede45ca3fa5b955c687b4cd3ae), commit `4aa4ed26519b15ede45ca3fa5b955c687b4cd3ae`, unchanged.
- Copyright RustDesk / Purslane Ltd. and contributors. The original [AGPL-3.0 text](LICENCE) and notices remain in the tree.
- Modified by Bid-i on 2026-12-07 for a Windows x64, portable, client-consented inbound support application. Changes cover app identity, immutable rendezvous/key selection, capabilities and consent, the Korean card, and a non-release CI packaging path.
- Each QA source tag `bidi-qa-<full SHA>` resolves to the exact build commit. The tag is source only, not a GitHub Release or a customer download. See [operator instructions](docs/OPERATOR-CLIENT.md) for the build and behavior.

The workflows on `bidi-main` build the default x64 Flutter/Rust bridge and the Bid-i EXE only. The upstream publish/notarize/update pipelines remain available as source at the upstream commit and are not enabled on Bid-i's branch.
