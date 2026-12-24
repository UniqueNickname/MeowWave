package app.meowwave.client

// Signed test-only identity, generated from the same deterministic Ed25519
// seed as Rust offline_access tests. Never added to release APK resources.
internal object PlaybackFixture {
    val profile = PlaybackProfile("33333333-3333-4333-8333-333333333333", "22222222-2222-4222-8222-222222222222")
    const val vault = """{"version":1,"installation":"11111111-1111-4111-8111-111111111111","session":{"server":"33333333-3333-4333-8333-333333333333","origin":"https://offline-fixture.invalid/","device":"f0a05319-6482-588d-8a59-1d4668c72fac","user":{"id":"22222222-2222-4222-8222-222222222222","username":"Native playback fixture","status":"active"},"access":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA","refresh":"RRRRRRRRRRRRRRRRRRRRRRRRRRRRRRRRRRRRRRRRRRR","pending_refresh":null,"offline":{"key":[138,136,227,221,116,9,241,149,253,82,219,45,60,186,93,114,202,103,9,191,29,148,18,27,243,116,136,1,180,15,111,92],"grant":"eyJhbGciOiJFZDI1NTE5IiwidHlwIjoibWVvd3dhdmUtb2ZmbGluZStqd3QiLCJqd2siOnsia3R5IjoiT0tQIiwiY3J2IjoiRWQyNTUxOSIsIngiOiJpb2pqM1hRSjhaWDlVdHN0UExwZGNzcG5DYjhkbEJJYjgzU0lBYlFQYjF3In19.eyJzdWIiOiIyMjIyMjIyMi0yMjIyLTQyMjItODIyMi0yMjIyMjIyMjIyMjIiLCJkZXZpY2VfaWQiOiJmMGEwNTMxOS02NDgyLTU4OGQtOGE1OS0xZDQ2NjhjNzJmYWMiLCJpYXQiOjEwMCwiZXhwIjoyMDB9.MZQYhmN_pHSIod_qBaU-_9IwqPKmaRx-1QhlUtl2ZtHcBo5LtZwJNHbJ4115JV0Id9D_KYkGLW0s9qPCXXVvBw"}},"pairing":null,"pending_purge":null}"""
}
