cask "penguin-mail" do
  name "Penguin Mail"
  desc "Mail and calendar for Linux and macOS"
  homepage "https://penguin-mail.com"

  version "1.1.2"
  arch arm: "arm64"
  sha256 arm:  "85ab68258cb55f72bc0a7ef156f6985a2f398c2b4450622266231a210dba4b1b"
  url "https://github.com/c9dev/penguin-mail/releases/download/v1.1.2/penguin-mail-1.1.2-macos-#{arch}-unsigned.zip"
  depends_on arch: :arm64

  app "Penguin Mail.app"
  binary "#{appdir}/Penguin Mail.app/Contents/MacOS/penguin-mail"

  zap trash: "~/Library/Application Support/penguin-mail"

  caveats <<~EOS
    The build is not notarized, so macOS blocks the first launch.
    Clear its quarantine attribute once and it opens normally:
      xattr -cr "#{appdir}/Penguin Mail.app"

    brew upgrade penguin-mail brings each new version.
  EOS

  livecheck do
    url :url
    strategy :github_latest
  end
end
