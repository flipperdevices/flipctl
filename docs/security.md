# Capabilities and approval

FlipCTL runs tools that touch radios and networks, and apps can be
registered at runtime by other machines and scripts. The rule: **declaring is cheap, granting happens on the device.**

## Capabilities

```yaml
spec:
  capabilities:
    network: true
    devices: [/dev/subghz0]
    rf_transmit: false
```

An app without capabilities can only show screens and run commands that
need nothing beyond the sandbox.

## Tiers

| Tier | Comes from | Approval | Lifetime |
|---|---|---|---|
| system | Ships with the device | None | Permanent; cannot be replaced by other tiers |
| installed | The owner | On the device, if it asks for capabilities | Permanent |
| ephemeral | A remote client or script, at runtime | On the device, if it asks for capabilities | Until restart |

Approval is a system screen with **Deny** on Escape and **Allow** on Run.
Its `confirm`/`reject` actions are reserved: apps cannot put them on their
own screens. Re-registering an app with the same or fewer capabilities does
not ask again; asking for more does.

## In the daemon (M2)

- `exec` commands run without a shell; templates fill whole arguments.
- `sh` scripts are fixed text in the manifest. Values reach them only through
  `env` and `args` (`"$HOST"`), never by pasting into the script, so a form
  value cannot inject commands.
- Each app's commands run in a bubblewrap sandbox: no network unless
  `network`, and only the device nodes listed.
- Per-app timeouts and output limits.
- `rf_transmit` additionally needs a hardware-level enable (a polkit-style
  rule on Linux), so a compromised app cannot transmit.
