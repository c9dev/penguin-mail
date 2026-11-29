cask "penguin-mail" do
  desc "Mail and calendar for Linux and macOS"
  version "1.0.12"
  arch arm: "arm64", intel: "x86_64"
  sha256 arm:  "b2dcf2e17dda069434afa2b96b7109813d244df67a2ed070e1c6259c4948215f",
         intel: "1629b3450131c4fc3d9011f43b41074d8d15d30256d846c05abb34b5caa77ef6"
  url "https://github.com/c9dev/penguin-mail/releases/download/v1.0.12/penguin-mail-1.0.12-macos-#{arch}-unsigned.zip"
  name "Penguin Mail"
  homepage "https://penguin-mail.com"

  app "Penguin Mail.app"
  binary "#{appdir}/Penguin Mail.app/Contents/MacOS/penguin-mail"

  caveats <<~EOS
    The build is not notarized, so macOS blocks the first launch.
    Clear its quarantine attribute once and it opens normally:
      xattr -cr "#{appdir}/Penguin Mail.app"

    brew upgrade penguin-mail brings each new version.
  EOS

  livecheck do
    url "https://github.com/c9dev/penguin-mail/releases.atom"
    strategy :github_releases
  end
end
