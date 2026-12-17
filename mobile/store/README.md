# Store drafts

Drafts for the App Store and Google Play. Nothing here has been submitted. The order of work is in `docs/superpowers/plans/2026-12-17-phone-store-release.md`.

| File | For |
|---|---|
| `ios/*.txt` | App Store listing and review notes |
| `android/*.txt` | Google Play listing and app access notes |
| `forms.md` | Privacy, data safety, rating and encryption forms, with the code behind each answer |
| `privacy-policy.md` | The policy page both stores need |
| `play-icon-512.png`, `play-feature-1024x500.png` | Google Play's icon and feature graphic, made by `../scripts/icons.sh` |

`__tests__/release/store-text.test.ts` checks the stores' length limits. The text describes the app as it is: change it when the app changes, for example when notifications arrive.
