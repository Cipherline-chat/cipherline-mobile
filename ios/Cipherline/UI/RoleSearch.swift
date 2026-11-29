import SwiftUI

/// The app's search field with its clear button (`clearable`): "Search N roles" (RoleSearchRule; desktop RolePickerList).
struct RoleSearchField: View {
    let count: Int
    @Binding var query: String
    var noun = "roles"
    var body: some View { ClSearchField(text: $query, placeholder: "Search \(count) \(noun)", clearable: true) }
}

/// The empty result: No roles match “q”.
struct NoRolesMatch: View {
    let query: String
    var noun = "roles"
    var body: some View { ClText("No \(noun) match “\(query.trimmingCharacters(in: .whitespaces))”", Cl.Roles.caption, tone: .tertiary).padding(.horizontal, 6).padding(.vertical, 6) }
}
