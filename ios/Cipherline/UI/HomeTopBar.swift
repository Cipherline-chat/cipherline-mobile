import SwiftUI

// ── The home pages' ONE top bar (ui-3 #13 / #15; twin of android ui/HomeTopBar.kt) ──────────
//
// Messages, Group chats and Friends share one bar that does not slide with the pager: only the title
// (and subtitle) cross-fades with the swipe position; the owner's avatar stays put and Friends' own
// actions fade in with its title. Pages draw `HomeBarSpace()` where their bar was, so the divider
// sits at the same height on all three. Toward Servers (own masthead) the bar leaves with Messages.
// WRITTEN BLIND (not compiled on this box).

/// The bar's fixed height = the old Messages bar (ClTopBar: the 44 pt avatar + 2 × 10 padding); the
/// subtitle is one line, so Friends no longer grows it.
let homeBarHeight: CGFloat = 64

final class FriendsBarState: ObservableObject {
    static let shared = FriendsBarState()
    @Published var summary = " "
    @Published var refreshing = false
    var onRefresh: () -> Void = {}
    var onAdd: () -> Void = {}
}

struct HomeBarSpace: View {
    var body: some View { Color.clear.frame(height: homeBarHeight + 1) }
}

struct HomeTopBar: View {
    let position: CGFloat
    let titles: [(Int, String)]
    let friendsIndex: Int
    let subtitle: String?
    let width: CGFloat
    let onSettings: () -> Void
    @ObservedObject private var fb = FriendsBarState.shared
    @Environment(\.dynamicTypeSize) private var dynamicType
    @State private var actionsW: CGFloat = 0

    private func alpha(_ i: Int) -> Double { Double(max(0, min(1, 1 - abs(position - CGFloat(i))))) }

    var body: some View {
        let first = titles.map(\.0).min() ?? 0
        let settled = Int(position.rounded())
        VStack(spacing: 0) {
            HStack(spacing: 10) {
                ZStack(alignment: .leading) {
                    ForEach(titles, id: \.0) { (i, t) in
                        let sub = subtitle ?? (i == friendsIndex && !fb.summary.trimmingCharacters(in: .whitespaces).isEmpty ? fb.summary : nil)
                        VStack(alignment: .leading, spacing: 0) {
                            ClText(t, Cl.Roles.topBarTitle, lines: 1)
                            if let sub { ClText(sub, Cl.Roles.spaceSub, tone: .tertiary, lines: 1) }
                        }
                        .padding(.leading, 8).padding(.trailing, i == friendsIndex ? actionsW + 8 : 0)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .opacity(alpha(i))
                        .accessibilityHidden(settled != i)
                        .accessibilityAddTraits(.isHeader)
                    }
                    if settled == friendsIndex {
                        HStack(spacing: 6) {
                            ClButton(variant: .ghost, size: .sm, enabled: !fb.refreshing, icon: .refresh, iconOnly: true, accessibilityLabel: "Refresh") { fb.onRefresh() }
                            if isNarrowLayout(dynamicType) { ClButton(size: .sm, icon: .addFriend, iconOnly: true, accessibilityLabel: "Add Friend") { fb.onAdd() } }
                            else { ClButton("Add Friend", size: .sm, icon: .addFriend) { fb.onAdd() } }
                        }
                        .background(GeometryReader { g in Color.clear.onAppear { actionsW = g.size.width } })
                        .frame(maxWidth: .infinity, alignment: .trailing)
                        .opacity(alpha(friendsIndex))
                    }
                }
                SettingsAvatarButton(onOpen: onSettings)
            }
            .padding(.leading, 6).padding(.trailing, 8).padding(.vertical, 10)
            .frame(height: homeBarHeight)
            Rectangle().fill(Cl.Colors.border).frame(height: 1)
        }
        .background(Cl.Colors.abyss.ignoresSafeArea(edges: .top))
        .offset(x: PagerBar.offset(position: position, first: first, width: width))
    }
}
