cask "penguin-mail" do
  name "Penguin Mail"
  desc "Mail and calendar for Linux and macOS"
  homepage "https://penguin-mail.com"

  version "1.1.4"
  arch arm: "arm64"
  sha256 arm:  "7a2f4194845470ecbabe3fed2c0f7e25de5c174284250a4a12a1a8367991e7dd"
  url "https://github.com/c9dev/penguin-mail/releases/download/v1.1.4/penguin-mail-1.1.4-macos-#{arch}-unsigned.zip"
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
