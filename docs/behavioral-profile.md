# usher behavioral profile

profile-version: 1

Generated from the egress registry in usher-core. Do not edit by hand; regenerate it with `cargo run -p usher-core --example behavioral_profile > docs/behavioral-profile.md`.

## Usher's own calls

### knowledge-update

- endpoint: GET https://knowledge.usher.invalid/{file}
- purpose: fetch the signed harness-knowledge file or its signature, when the person asks for an update
- class: person-started
- answer limit: 1048576 bytes
- redirects: none allowed
- fields sent:
  - user-agent (header): the program name, fixed; no version and nothing about the person or host
  - file (path): which published file: the knowledge file or its signature

## Delegated runs

- brew: network access is the installer's, under its own settings
- mise: network access is the installer's, under its own settings
- uv: network access is the installer's, under its own settings
- npm: network access is the installer's, under its own settings
- git clone: network access is the installer's, under its own settings
- sideshow: network access is the installer's, under its own settings
- vendor installers: network access is the installer's, under its own settings
- usher update: network access is the installer's, under its own settings
