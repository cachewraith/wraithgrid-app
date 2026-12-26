# Homebrew cask for Beekumi. Version and hashes are written by scripts/update-packaging.sh
# from the release's SHA256SUMS.txt; publish by copying this file into a tap
# (e.g. cachewraith/homebrew-tap: Casks/beekumi.rb), then: brew install --cask cachewraith/tap/beekumi
cask "beekumi" do
  arch arm: "arm64", intel: "x64"

  version "2.20.0"
  sha256 arm:   "e3dbe9a360a367b2c26ca857ba8bc89f4c46cf7658559c7a3e2d5f839b378188",
         intel: "e647bf0c2881db3be34dd1ffad0c0de7a6f8940e95ebb45cac1157c0dab5d7c9"

  url "https://github.com/cachewraith/wraithgrid/releases/download/v#{version}/Beekumi-#{version}-mac-#{arch}.dmg"
  name "Beekumi"
  desc "Run many agent CLI sessions side by side, each with its own account"
  homepage "https://github.com/cachewraith/wraithgrid"

  livecheck do
    url :url
    strategy :github_latest
  end

  depends_on macos: ">= :monterey"

  app "Beekumi.app"

  zap trash: [
    "~/Library/Application Support/beekumi",
    "~/Library/Application Support/wraithgrid",
    "~/Library/Logs/Beekumi",
    "~/Library/Preferences/dev.cachewraith.wraithgrid.plist",
  ]

  caveats <<~EOS
    Beekumi is ad-hoc signed and not notarized yet: the first launch asks for confirmation
    in System Settings → Privacy & Security. Accounts live in ~/.beekumi
    (~/.wraithgrid if you had Wraithgrid), which zap leaves alone.
  EOS
end
