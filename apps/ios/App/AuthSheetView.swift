import SwiftUI

struct AuthSheetView: View {
    @Bindable var session: AppSession

    var body: some View {
        RouterConnectionView(session: session, isSheet: true)
    }
}
