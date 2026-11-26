@Library('homelab') _

def remotes = scm.userRemoteConfigs
def branches = scm.branches
def revision = params.SOURCE_SHA
if (remotes.size() != 1 || branches.size() != 1 ||
    remotes[0].url != 'https://github.com/rankupgames/csharp-lint.git' ||
    !(revision instanceof String) || !(revision ==~ /[0-9a-f]{40}/) ||
    !(branches[0].name in [revision, '${SOURCE_SHA}'])) {
    error('csharp_lint_ci_source_invalid')
}
def refspec = remotes[0].refspec
def branchMatch = refspec =~ /^\+refs\/heads\/([A-Za-z0-9][A-Za-z0-9._\/-]{0,127}):refs\/remotes\/origin\/\1$/
if (!branchMatch.matches()) {
    error('csharp_lint_ci_refspec_invalid')
}
def branch = branchMatch.group(1)
branchMatch = null
def artifacts = 'dist/*.tar.gz,dist/*.sha256'

homelabPipeline(
    agentLabel: 'homelab-dev3-linux',
    branch: branch,
    sourceRepository: remotes[0].url,
    scmCredentialId: remotes[0].credentialsId,
    sourceRevisionParameter: 'SOURCE_SHA',
    scriptPath: 'Jenkinsfile',
    pipelineRevision: revision,
    timeoutMinutes: 45,
    lanes: [
        'linux-x64': [os: 'linux', queueProfile: 'small-web',
            checkCommand: 'PATH="$HOME/.cargo/bin:$PATH" python3 scripts/release.py --bench',
            artifacts: artifacts],
        'win-x64': [os: 'windows', queueProfile: 'small-web', nativeAgentLabel: 'wia-dev3-windows-unity',
            nativeWindows: [distribution: 'Ubuntu',
                guardScript: 'resources/homelab/windows-worker/guard.ps1',
                temporaryDirectory: '\\\\wsl.localhost\\Ubuntu\\srv\\jenkins-ci\\execution\\windows\\tmp'],
            checkCommand: 'python scripts/release.py',
            artifacts: artifacts],
    ]
)
