// What the stores check in the native projects, so a slip shows up here and not
// in a rejected upload. (Store text lengths: store-text.test.ts.)
import { readFileSync } from "node:fs";
import { join } from "node:path";

const root = join(__dirname, "../..");
const text = (p: string) => readFileSync(join(root, p), "utf8");
/** Width, height and colour type (2 = no transparency, 6 = with) of a PNG. */
const png = (p: string) => {
  const b = readFileSync(join(root, p));
  return { w: b.readUInt32BE(16), h: b.readUInt32BE(20), colour: b[25] };
};
const version = JSON.parse(text("package.json")).version as string;
const plist = text("ios/Plutos/Info.plist");
const gradle = text("android/app/build.gradle");
const manifest = text("android/app/src/main/AndroidManifest.xml");

describe("version", () => {
  it("is three plain numbers, which is all both stores take", () => expect(version).toMatch(/^\d+\.\d+\.\d+$/));

  it("is the same on the iPhone as in package.json", () => {
    const found = [...text("ios/Plutos.xcodeproj/project.pbxproj").matchAll(/MARKETING_VERSION = ([^;]+);/g)].map((m) => m[1]);
    expect(found).toEqual([version, version]);
  });

  it("is read from package.json on Android", () => expect(gradle).toContain("versionName plutosVersion"));
});

describe("signing", () => {
  it("never signs a release with the public debug key unless asked to", () => {
    const release = gradle.slice(gradle.indexOf("        release {"));
    expect(release).toMatch(/signingConfig hasUploadKey \? signingConfigs\.upload : \(project\.hasProperty\("plutosTestSigning"\) \? signingConfigs\.debug : null\)/);
  });
});

describe("icons and launch screen", () => {
  it("has the iPhone icon at 1024 with no transparency", () =>
    expect(png("ios/Plutos/Images.xcassets/AppIcon.appiconset/AppIcon.png")).toEqual({ w: 1024, h: 1024, colour: 2 }));

  it("has Google Play's icon at 512 with an alpha channel", () => expect(png("store/play-icon-512.png")).toEqual({ w: 512, h: 512, colour: 6 }));

  it.each([
    ["mdpi", 108],
    ["hdpi", 162],
    ["xhdpi", 216],
    ["xxhdpi", 324],
    ["xxxhdpi", 432],
  ])("has the adaptive icon's layers at %s", (d, size) => {
    for (const layer of ["foreground", "monochrome"]) {
      expect(png(`android/app/src/main/res/mipmap-${d}/ic_launcher_${layer}.png`)).toEqual({ w: size, h: size, colour: 6 });
    }
  });

  it("starts on the app's own launch screen, not the template's", () => {
    const launch = text("ios/Plutos/LaunchScreen.storyboard");
    expect(launch).toContain('image="LaunchMark"');
    expect(launch).not.toContain("React Native");
  });
});

describe("permissions", () => {
  it("says in plain words why it asks, on the iPhone", () => {
    for (const key of ["NSCameraUsageDescription", "NSFaceIDUsageDescription"]) {
      expect(plist).toMatch(new RegExp(`<key>${key}</key>\\s*<string>Plutos uses [^<]{20,}</string>`));
    }
  });

  it("asks for the network and the camera only, on Android", () => {
    const asked = [...manifest.matchAll(/uses-permission android:name="android\.permission\.(\w+)"/g)].map((m) => m[1]);
    expect(asked).toEqual(["INTERNET", "CAMERA"]);
  });

  it("drops the install-referrer permission a library brings", () =>
    expect(manifest).toMatch(/BIND_GET_INSTALL_REFERRER_SERVICE" tools:node="remove"/));

  it("keeps the pairing out of Android backups", () => expect(manifest).toContain('android:allowBackup="false"'));
});
