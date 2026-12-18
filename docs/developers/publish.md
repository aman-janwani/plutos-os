# Publish your app

The Plutos App store searches three places. Publish in one of them, and your app can be found on Plutos. There's no Plutos account, no fee and no review of our own.

| Where | Good for | How |
|---|---|---|
| Flathub | Most desktop apps | [Flathub's guide for app authors](https://docs.flathub.org/docs/for-app-authors/submission) |
| Snap Store | Apps that also target Ubuntu | [Snapcraft's documentation](https://snapcraft.io/docs) |
| Ubuntu's archive | Established open-source projects | [Ubuntu's packaging guide](https://canonical-ubuntu-packaging-guide.readthedocs-hosted.com/) |

If your app is in more than one, the App store shows it once and lets people choose another source.

## What people see

The App store takes your name, summary, description, pictures and version from the source you publish in. On Flathub that's your MetaInfo file. It also says in plain words what your app may reach, so ask for as few permissions as you can.

## Accessibility inside Flatpak and Snap

The assistant can read apps in both. Two things can hide your window from it:

- the Flatpak is built without access to the accessibility bus. The default is fine, so don't take it away;
- two processes of the same app both claim the window. Plutos can't tell which one is right, and hides it.

Run [`pikko pap dump`](test-your-app.md) on the packaged version too, not only on your development build.

## Before you publish

- [ ] The [checklist for names](test-your-app.md#checklist) is done.
- [ ] `desktop-file-validate` accepts your launcher.
- [ ] The app id is one that you can keep for ever.
- [ ] The description is honest about what the app needs and what it sends.

## Words to use

You can say that your app works on Plutos OS. Please don't say that Plutos checked, approved or recommends it, because we don't do that for any app.
