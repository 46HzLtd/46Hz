namespace Hz46.Mgr.Core.Services;

/// <summary>
/// The names of the manager's code strings in <c>apps/native/mgr/Strings/en-US/Resources.resw</c> (the entries without
/// a dot; the dotted ones are x:Uid properties of the pages). Add a string to both; Hz46.Tests checks that every name
/// here is in the file.
/// </summary>
public static class TextKeys
{
    public const string AppTitle = "AppTitle";
    public const string BusyRefreshing = "BusyRefreshing";
    public const string BusyRestarting = "BusyRestarting";
    public const string BusyStarting = "BusyStarting";
    public const string BusyStopping = "BusyStopping";
    public const string BusyStoppingTrial = "BusyStoppingTrial";
    public const string ClockMessage = "ClockMessage";
    public const string ClockTitle = "ClockTitle";
    public const string ConfigCheckFailedTitle = "ConfigCheckFailedTitle";
    public const string ConfigErrorTitle = "ConfigErrorTitle";
    public const string ConfigWarningTitle = "ConfigWarningTitle";
    public const string DatabaseValue = "DatabaseValue";
    public const string DetailAccount = "DetailAccount";
    public const string DetailLastExit = "DetailLastExit";
    public const string DetailProcess = "DetailProcess";
    public const string DetailStartType = "DetailStartType";
    public const string DialogCancel = "DialogCancel";
    public const string DialogClose = "DialogClose";
    public const string DiskMessage = "DiskMessage";
    public const string DiskTitle = "DiskTitle";
    public const string DurationDaysHours = "DurationDaysHours";
    public const string DurationHoursMinutes = "DurationHoursMinutes";
    public const string DurationMinutes = "DurationMinutes";
    public const string DurationSeconds = "DurationSeconds";
    public const string EnvFileChosen = "EnvFileChosen";
    public const string EnvFileFromService = "EnvFileFromService";
    public const string EnvFileInvalidTitle = "EnvFileInvalidTitle";
    public const string EnvFileNone = "EnvFileNone";
    public const string EnvFileUnknownMessage = "EnvFileUnknownMessage";
    public const string EnvFileUnknownTitle = "EnvFileUnknownTitle";
    public const string EnvironmentInvalid = "EnvironmentInvalid";
    public const string FailureExitCode = "FailureExitCode";
    public const string FailureInvalidOutput = "FailureInvalidOutput";
    public const string FailureStartFailed = "FailureStartFailed";
    public const string FailureTimedOut = "FailureTimedOut";
    public const string FailureToolMissing = "FailureToolMissing";
    public const string HealthDegradedMessage = "HealthDegradedMessage";
    public const string HealthDegradedShort = "HealthDegradedShort";
    public const string HealthDegradedTitle = "HealthDegradedTitle";
    public const string HealthNoAnswerMessage = "HealthNoAnswerMessage";
    public const string HealthNoAnswerShort = "HealthNoAnswerShort";
    public const string HealthNoAnswerTitle = "HealthNoAnswerTitle";
    public const string HealthOk = "HealthOk";
    public const string IndexerConfigTitle = "IndexerConfigTitle";
    public const string IndexerHealthOk = "IndexerHealthOk";
    public const string IndexerHealthStarting = "IndexerHealthStarting";
    public const string IndexerHealthTitle = "IndexerHealthTitle";
    public const string IndexerNotIncluded = "IndexerNotIncluded";
    public const string IndexerStatusFailedTitle = "IndexerStatusFailedTitle";
    public const string IndexerVersion = "IndexerVersion";
    public const string IndexerWarningTitle = "IndexerWarningTitle";
    public const string LastUpdated = "LastUpdated";
    public const string LogFilterAll = "LogFilterAll";
    public const string LogFilterErrors = "LogFilterErrors";
    public const string LogFilterInfo = "LogFilterInfo";
    public const string LogFilterWarnings = "LogFilterWarnings";
    public const string LogsEmpty = "LogsEmpty";
    public const string LogsFileTail = "LogsFileTail";
    public const string LogsFileWhole = "LogsFileWhole";
    public const string LogsFiltered = "LogsFiltered";
    public const string LogsNoFile = "LogsNoFile";
    public const string LogsOlderFile = "LogsOlderFile";
    public const string LogSourceIndexer = "LogSourceIndexer";
    public const string LogSourceServer = "LogSourceServer";
    public const string LogSourceTrial = "LogSourceTrial";
    public const string LogsReadFailed = "LogsReadFailed";
    public const string LogsStdoutIndexer = "LogsStdoutIndexer";
    public const string LogsStdoutServer = "LogsStdoutServer";
    public const string LogsTrialEmpty = "LogsTrialEmpty";
    public const string LogsTrialIdle = "LogsTrialIdle";
    public const string MoreFindings = "MoreFindings";
    public const string MoreFindingsMessage = "MoreFindingsMessage";
    public const string NoAddressMessage = "NoAddressMessage";
    public const string NoAddressTitle = "NoAddressTitle";
    public const string NoAdminMessage = "NoAdminMessage";
    public const string NoAdminTitle = "NoAdminTitle";
    public const string NoStaffMessage = "NoStaffMessage";
    public const string NotAvailable = "NotAvailable";
    public const string OriginUnavailableTitle = "OriginUnavailableTitle";
    public const string PendingMaskingMessage = "PendingMaskingMessage";
    public const string PendingMaskingTitle = "PendingMaskingTitle";
    public const string RestartConfirmAccept = "RestartConfirmAccept";
    public const string RestartConfirmMessage = "RestartConfirmMessage";
    public const string RestartConfirmTitle = "RestartConfirmTitle";
    public const string SealFailuresMessage = "SealFailuresMessage";
    public const string SealFailuresTitle = "SealFailuresTitle";
    public const string SealKeyExpiringMessage = "SealKeyExpiringMessage";
    public const string SealKeyExpiringTitle = "SealKeyExpiringTitle";
    public const string SealKeysTitle = "SealKeysTitle";
    public const string SealNotConfiguredMessage = "SealNotConfiguredMessage";
    public const string SealNotConfiguredTitle = "SealNotConfiguredTitle";
    public const string ServerMissingMessage = "ServerMissingMessage";
    public const string ServerMissingTitle = "ServerMissingTitle";
    public const string ServerStatusFailedTitle = "ServerStatusFailedTitle";
    public const string ServerWarningTitle = "ServerWarningTitle";
    public const string ServiceNotInstalledMessage = "ServiceNotInstalledMessage";
    public const string ServiceNotInstalledTitle = "ServiceNotInstalledTitle";
    public const string ServiceOutsideMessage = "ServiceOutsideMessage";
    public const string ServiceOutsideTitle = "ServiceOutsideTitle";
    public const string ServiceQueryFailedTitle = "ServiceQueryFailedTitle";
    public const string ServiceRestarted = "ServiceRestarted";
    public const string ServiceRestartFailed = "ServiceRestartFailed";
    public const string ServiceStarted = "ServiceStarted";
    public const string ServiceStartFailed = "ServiceStartFailed";
    public const string ServiceStopFailed = "ServiceStopFailed";
    public const string ServiceStopped = "ServiceStopped";
    public const string ServiceUnsupportedTitle = "ServiceUnsupportedTitle";
    public const string SnapshotRecorded = "SnapshotRecorded";
    public const string SnapshotWarning = "SnapshotWarning";
    public const string StaffSkippedMessage = "StaffSkippedMessage";
    public const string StaffSkippedTitle = "StaffSkippedTitle";
    public const string StaffUnavailableTitle = "StaffUnavailableTitle";
    public const string StartConfirmAccept = "StartConfirmAccept";
    public const string StartConfirmMessage = "StartConfirmMessage";
    public const string StartConfirmTitle = "StartConfirmTitle";
    public const string StateNotInstalled = "StateNotInstalled";
    public const string StatePaused = "StatePaused";
    public const string StateRunning = "StateRunning";
    public const string StateStarting = "StateStarting";
    public const string StateStopped = "StateStopped";
    public const string StateStopping = "StateStopping";
    public const string StateUnknown = "StateUnknown";
    public const string StateUnsupported = "StateUnsupported";
    public const string StopConfirmAccept = "StopConfirmAccept";
    public const string StopConfirmMessage = "StopConfirmMessage";
    public const string StopConfirmTitle = "StopConfirmTitle";
    public const string TheFile = "TheFile";
    public const string TrialAddressInUse = "TrialAddressInUse";
    public const string TrialConfirmAccept = "TrialConfirmAccept";
    public const string TrialConfirmMessage = "TrialConfirmMessage";
    public const string TrialConfirmTitle = "TrialConfirmTitle";
    public const string TrialEnded = "TrialEnded";
    public const string TrialExitedMessage = "TrialExitedMessage";
    public const string TrialExitedTitle = "TrialExitedTitle";
    public const string TrialFailedTitle = "TrialFailedTitle";
    public const string TrialIdle = "TrialIdle";
    public const string TrialNeedsEnvFile = "TrialNeedsEnvFile";
    public const string TrialRunning = "TrialRunning";
    public const string TrialServiceRunning = "TrialServiceRunning";
    public const string TrialStartedMessage = "TrialStartedMessage";
    public const string TrialStartedTitle = "TrialStartedTitle";
    public const string TrialStopping = "TrialStopping";
    public const string TrialTitle = "TrialTitle";
    public const string VersionDiffers = "VersionDiffers";
    public const string VersionSame = "VersionSame";

    // Settings page
    public const string BusyLoadingSettings = "BusyLoadingSettings";
    public const string BusyChecking = "BusyChecking";
    public const string BusySaving = "BusySaving";
    public const string BusyGenerating = "BusyGenerating";
    public const string GroupServer = "GroupServer";
    public const string GroupSecrets = "GroupSecrets";
    public const string GroupStorage = "GroupStorage";
    public const string GroupPaths = "GroupPaths";
    public const string GroupSeal = "GroupSeal";
    public const string GroupProxy = "GroupProxy";
    public const string GroupMcp = "GroupMcp";
    public const string GroupAi = "GroupAi";
    public const string GroupLogging = "GroupLogging";
    public const string GroupRetired = "GroupRetired";
    public const string GroupOther = "GroupOther";
    public const string GroupSecretsDescription = "GroupSecretsDescription";
    public const string GroupPathsDescription = "GroupPathsDescription";
    public const string GroupSealDescription = "GroupSealDescription";
    public const string GroupAiDescription = "GroupAiDescription";
    public const string GroupRetiredDescription = "GroupRetiredDescription";
    public const string BadgeRequired = "BadgeRequired";
    public const string BadgeToolsOnly = "BadgeToolsOnly";
    public const string BadgeRetired = "BadgeRetired";
    public const string SettingDefault = "SettingDefault";
    public const string SettingNoDefault = "SettingNoDefault";
    public const string SettingOptionDefault = "SettingOptionDefault";
    public const string SettingOptionNotSet = "SettingOptionNotSet";
    public const string SettingOptionUnknown = "SettingOptionUnknown";
    public const string SecretSet = "SecretSet";
    public const string SecretNotSet = "SecretNotSet";
    public const string SecretPlaceholder = "SecretPlaceholder";
    public const string ChangePending = "ChangePending";
    public const string ChangeRemove = "ChangeRemove";
    public const string ChangeNewSecret = "ChangeNewSecret";
    public const string SessionSecretWarning = "SessionSecretWarning";
    public const string SecretReplaceWarning = "SecretReplaceWarning";
    public const string SettingRemoveName = "SettingRemoveName";
    public const string SettingGenerateName = "SettingGenerateName";
    public const string SettingUndoName = "SettingUndoName";
    public const string SettingSecretBoxName = "SettingSecretBoxName";
    public const string SettingsPending = "SettingsPending";
    public const string SettingsEnvFile = "SettingsEnvFile";
    public const string NoEnvFileTitle = "NoEnvFileTitle";
    public const string NoEnvFileMessage = "NoEnvFileMessage";
    public const string EnvFileMissingTitle = "EnvFileMissingTitle";
    public const string EnvFileMissingMessage = "EnvFileMissingMessage";
    public const string DescribeFailedTitle = "DescribeFailedTitle";
    public const string ShowFailedTitle = "ShowFailedTitle";
    public const string UnknownVariableTitle = "UnknownVariableTitle";
    public const string UnknownVariableMessage = "UnknownVariableMessage";
    public const string CheckValidTitle = "CheckValidTitle";
    public const string CheckValidMessage = "CheckValidMessage";
    public const string CheckValidProposed = "CheckValidProposed";
    public const string CheckInvalidTitle = "CheckInvalidTitle";
    public const string CheckInvalidMessage = "CheckInvalidMessage";
    public const string SaveConfirmTitle = "SaveConfirmTitle";
    public const string SaveConfirmMessage = "SaveConfirmMessage";
    public const string SaveConfirmSecret = "SaveConfirmSecret";
    public const string SaveConfirmInvalid = "SaveConfirmInvalid";
    public const string SaveConfirmRestart = "SaveConfirmRestart";
    public const string SaveConfirmAccept = "SaveConfirmAccept";
    public const string SavedTitle = "SavedTitle";
    public const string SavedMessage = "SavedMessage";
    public const string SavedNothing = "SavedNothing";
    public const string SavedRecorded = "SavedRecorded";
    public const string SaveFailedTitle = "SaveFailedTitle";
    public const string SavedInvalidTitle = "SavedInvalidTitle";
    public const string ChangeWarningTitle = "ChangeWarningTitle";
    public const string HistoryWarningTitle = "HistoryWarningTitle";
    public const string RestartBannerMessage = "RestartBannerMessage";
    public const string RestartNeededTitle = "RestartNeededTitle";
    public const string GenerateConfirmTitle = "GenerateConfirmTitle";
    public const string GenerateConfirmMessage = "GenerateConfirmMessage";
    public const string GenerateConfirmAccept = "GenerateConfirmAccept";
    public const string GeneratedTitle = "GeneratedTitle";
    public const string GenerateFailedTitle = "GenerateFailedTitle";

    // First-run setup
    public const string SetupStepEnvFile = "SetupStepEnvFile";
    public const string SetupStepSeal = "SetupStepSeal";
    public const string SetupStepAddress = "SetupStepAddress";
    public const string SetupStepService = "SetupStepService";
    public const string SetupStepAdmin = "SetupStepAdmin";
    public const string SetupStepFinish = "SetupStepFinish";
    public const string SetupStepHeading = "SetupStepHeading";
    public const string SetupStepAccessible = "SetupStepAccessible";
    public const string SetupStepDone = "SetupStepDone";
    public const string SetupStepNotDone = "SetupStepNotDone";
    public const string BusySetupReading = "BusySetupReading";
    public const string BusyCreatingEnvFile = "BusyCreatingEnvFile";
    public const string BusyCreatingSigningKey = "BusyCreatingSigningKey";
    public const string BusyImportingKeys = "BusyImportingKeys";
    public const string BusySavingAddress = "BusySavingAddress";
    public const string BusyInstalling = "BusyInstalling";
    public const string BusyCreatingAdmin = "BusyCreatingAdmin";
    public const string PathRequired = "PathRequired";
    public const string FolderCreateFailed = "FolderCreateFailed";
    public const string NoneListed = "NoneListed";
    public const string EnvFileStateNone = "EnvFileStateNone";
    public const string EnvFileStateMissing = "EnvFileStateMissing";
    public const string EnvFileStateReady = "EnvFileStateReady";
    public const string EnvFileStateIncomplete = "EnvFileStateIncomplete";
    public const string EnvFileCreatedTitle = "EnvFileCreatedTitle";
    public const string EnvFileCreatedMessage = "EnvFileCreatedMessage";
    public const string EnvFileCreateFailedTitle = "EnvFileCreateFailedTitle";
    public const string SetupNeedsEnvFileTitle = "SetupNeedsEnvFileTitle";
    public const string SetupNeedsEnvFileMessage = "SetupNeedsEnvFileMessage";
    public const string SigningKeyMissing = "SigningKeyMissing";
    public const string SigningKeyFileMissing = "SigningKeyFileMissing";
    public const string SigningKeyReady = "SigningKeyReady";
    public const string SigningKeyCreatedTitle = "SigningKeyCreatedTitle";
    public const string SigningKeyCreatedMessage = "SigningKeyCreatedMessage";
    public const string SigningKeyFailedTitle = "SigningKeyFailedTitle";
    public const string SigningPublicHalfTitle = "SigningPublicHalfTitle";
    public const string SigningPublicHalf = "SigningPublicHalf";
    public const string PublicKeysNone = "PublicKeysNone";
    public const string PublicKeyLine = "PublicKeyLine";
    public const string KeyNoExpiry = "KeyNoExpiry";
    public const string KeyExpires = "KeyExpires";
    public const string KeyExpiresSoon = "KeyExpiresSoon";
    public const string KeyFileMissing = "KeyFileMissing";
    public const string PublicKeysNeedPath = "PublicKeysNeedPath";
    public const string PublicKeysTooMany = "PublicKeysTooMany";
    public const string PublicKeyMissing = "PublicKeyMissing";
    public const string PublicKeyTooLarge = "PublicKeyTooLarge";
    public const string PublicKeySecret = "PublicKeySecret";
    public const string PublicKeyUnreadable = "PublicKeyUnreadable";
    public const string PublicKeysImportedTitle = "PublicKeysImportedTitle";
    public const string PublicKeysImportFailedTitle = "PublicKeysImportFailedTitle";
    public const string SealCheckFailedTitle = "SealCheckFailedTitle";
    public const string SealStateOkText = "SealStateOkText";
    public const string SealStateBroken = "SealStateBroken";
    public const string SealStateNotConfiguredText = "SealStateNotConfiguredText";
    public const string AddressSavedTitle = "AddressSavedTitle";
    public const string AddressStateValid = "AddressStateValid";
    public const string AddressStateInvalid = "AddressStateInvalid";
    public const string AddressStateUnknown = "AddressStateUnknown";
    public const string ServiceInstallConfirmTitle = "ServiceInstallConfirmTitle";
    public const string ServiceInstallConfirmMessage = "ServiceInstallConfirmMessage";
    public const string ServiceInstallConfirmAccept = "ServiceInstallConfirmAccept";
    public const string ServiceInstalledTitle = "ServiceInstalledTitle";
    public const string ServiceInstallFailedTitle = "ServiceInstallFailedTitle";
    public const string ServiceInstallWarningTitle = "ServiceInstallWarningTitle";
    public const string ServiceEnvFileDiffersTitle = "ServiceEnvFileDiffersTitle";
    public const string ServiceEnvFileDiffersMessage = "ServiceEnvFileDiffersMessage";
    public const string AdminStateUnknown = "AdminStateUnknown";
    public const string AdminStateHas = "AdminStateHas";
    public const string AdminStateNone = "AdminStateNone";
    public const string AdminCreatedTitle = "AdminCreatedTitle";
    public const string AdminCreatedMessage = "AdminCreatedMessage";
    public const string AdminCreateFailedTitle = "AdminCreateFailedTitle";
    public const string WordsTitle = "WordsTitle";
    public const string WordsAddedMessage = "WordsAddedMessage";
    public const string WordsResetMessage = "WordsResetMessage";
    public const string WordsClose = "WordsClose";
    public const string FinishConsoleReady = "FinishConsoleReady";
    public const string FinishConsoleUnknown = "FinishConsoleUnknown";

    // Staff page
    public const string BusyLoadingStaff = "BusyLoadingStaff";
    public const string BusyAddingStaff = "BusyAddingStaff";
    public const string BusyResettingWords = "BusyResettingWords";
    public const string BusyDisabling = "BusyDisabling";
    public const string BusyEnabling = "BusyEnabling";
    public const string StaffRoleAdmin = "StaffRoleAdmin";
    public const string StaffRoleModerator = "StaffRoleModerator";
    public const string StaffRoleCounselor = "StaffRoleCounselor";
    public const string StaffStatusActive = "StaffStatusActive";
    public const string StaffStatusDisabled = "StaffStatusDisabled";
    public const string StaffPasskeyOne = "StaffPasskeyOne";
    public const string StaffPasskeys = "StaffPasskeys";
    public const string StaffEnrollmentPending = "StaffEnrollmentPending";
    public const string StaffEnrollmentExpired = "StaffEnrollmentExpired";
    public const string StaffNeedsReset = "StaffNeedsReset";
    public const string StaffRepresentative = "StaffRepresentative";
    public const string StaffDevSeeded = "StaffDevSeeded";
    public const string StaffLastLogin = "StaffLastLogin";
    public const string StaffNeverSignedIn = "StaffNeverSignedIn";
    public const string StaffCreated = "StaffCreated";
    public const string StaffSummary = "StaffSummary";
    public const string StaffEmpty = "StaffEmpty";
    public const string StaffVersionTitle = "StaffVersionTitle";
    public const string StaffNoAdminMessage = "StaffNoAdminMessage";
    public const string StaffAddedTitle = "StaffAddedTitle";
    public const string StaffAddedMessage = "StaffAddedMessage";
    public const string StaffAddFailedTitle = "StaffAddFailedTitle";
    public const string ResetConfirmTitle = "ResetConfirmTitle";
    public const string ResetConfirmMessage = "ResetConfirmMessage";
    public const string ResetConfirmAccept = "ResetConfirmAccept";
    public const string StaffResetTitle = "StaffResetTitle";
    public const string StaffResetMessage = "StaffResetMessage";
    public const string StaffResetDisabled = "StaffResetDisabled";
    public const string StaffResetFailedTitle = "StaffResetFailedTitle";
    public const string DisableConfirmTitle = "DisableConfirmTitle";
    public const string DisableConfirmMessage = "DisableConfirmMessage";
    public const string DisableConfirmAccept = "DisableConfirmAccept";
    public const string StaffDisabledTitle = "StaffDisabledTitle";
    public const string StaffEnabledTitle = "StaffEnabledTitle";
    public const string StaffUnchangedMessage = "StaffUnchangedMessage";
    public const string StaffChangeFailedTitle = "StaffChangeFailedTitle";
    public const string StaffResetName = "StaffResetName";
    public const string StaffDisableName = "StaffDisableName";
    public const string StaffEnableName = "StaffEnableName";

    // Seal and records page
    public const string BusyLoadingSeal = "BusyLoadingSeal";
    public const string SealStatusFailedTitle = "SealStatusFailedTitle";
    public const string SealSigningRole = "SealSigningRole";
    public const string SealPublicRole = "SealPublicRole";
    public const string SealKeyPresent = "SealKeyPresent";
    public const string SealKeyFileMissing = "SealKeyFileMissing";
    public const string SealKeyReadable = "SealKeyReadable";
    public const string SealKeyExpiresSoonState = "SealKeyExpiresSoonState";
    public const string SealWarningTitle = "SealWarningTitle";
    public const string RetentionValue = "RetentionValue";
    public const string NewestFailed = "NewestFailed";
    public const string NoFailures = "NoFailures";
    public const string CountedAt = "CountedAt";
    public const string SealStateSealed = "SealStateSealed";
    public const string SealStateNoKey = "SealStateNoKey";
    public const string SealStateNoAddress = "SealStateNoAddress";
    public const string SealStateFailed = "SealStateFailed";
    public const string SealCountAccessible = "SealCountAccessible";

    // Configuration history page
    public const string BusyLoadingHistory = "BusyLoadingHistory";
    public const string BusyLoadingDiff = "BusyLoadingDiff";
    public const string BusyRestoring = "BusyRestoring";
    public const string BusySnapshot = "BusySnapshot";
    public const string HistoryDir = "HistoryDir";
    public const string HistoryEmpty = "HistoryEmpty";
    public const string HistoryFailedTitle = "HistoryFailedTitle";
    public const string HistoryEntryWhen = "HistoryEntryWhen";
    public const string HistoryEntryFiles = "HistoryEntryFiles";
    public const string HistoryEntryVariables = "HistoryEntryVariables";
    public const string HistoryEntryAccessible = "HistoryEntryAccessible";
    public const string DiffFailedTitle = "DiffFailedTitle";
    public const string DiffHeader = "DiffHeader";
    public const string DiffNoChanges = "DiffNoChanges";
    public const string DiffFileAdded = "DiffFileAdded";
    public const string DiffFileRemoved = "DiffFileRemoved";
    public const string DiffFileModified = "DiffFileModified";
    public const string DiffHunkHeader = "DiffHunkHeader";
    public const string DiffAddedAccessible = "DiffAddedAccessible";
    public const string DiffRemovedAccessible = "DiffRemovedAccessible";
    public const string DiffContextAccessible = "DiffContextAccessible";
    public const string RestoreConfirmTitle = "RestoreConfirmTitle";
    public const string RestoreConfirmMessageServer = "RestoreConfirmMessageServer";
    public const string RestoreConfirmMessageIndexer = "RestoreConfirmMessageIndexer";
    public const string RestoreConfirmAccept = "RestoreConfirmAccept";
    public const string RestoredTitle = "RestoredTitle";
    public const string RestoredSetBack = "RestoredSetBack";
    public const string RestoredRemoved = "RestoredRemoved";
    public const string RestoredSettingsFile = "RestoredSettingsFile";
    public const string RestoredNothing = "RestoredNothing";
    public const string RestoredWritten = "RestoredWritten";
    public const string RestoredSecretsTitle = "RestoredSecretsTitle";
    public const string RestoredSecrets = "RestoredSecrets";
    public const string RestoreFailedTitle = "RestoreFailedTitle";
    public const string RestoreRejectedTitle = "RestoreRejectedTitle";
    public const string IndexerFindingTitle = "IndexerFindingTitle";
    public const string SnapshotDoneTitle = "SnapshotDoneTitle";
    public const string SnapshotNothing = "SnapshotNothing";
    public const string SnapshotFailedTitle = "SnapshotFailedTitle";

    // Indexer page
    public const string BusyLoadingIndexer = "BusyLoadingIndexer";
    public const string BusyCheckingIndexerFile = "BusyCheckingIndexerFile";
    public const string BusySavingIndexerFile = "BusySavingIndexerFile";
    public const string IndexerMissingMessage = "IndexerMissingMessage";
    public const string IndexerNotInstalledMessage = "IndexerNotInstalledMessage";
    public const string IndexerOutsideMessage = "IndexerOutsideMessage";
    public const string IndexerStartConfirmMessage = "IndexerStartConfirmMessage";
    public const string IndexerStopConfirmMessage = "IndexerStopConfirmMessage";
    public const string IndexerRestartConfirmMessage = "IndexerRestartConfirmMessage";
    public const string IndexerVersionDiffers = "IndexerVersionDiffers";
    public const string IndexerLogStdout = "IndexerLogStdout";
    public const string IndexerDirectoryValue = "IndexerDirectoryValue";
    public const string IndexerDirectoryStarting = "IndexerDirectoryStarting";
    public const string IndexerDirectoryUnknown = "IndexerDirectoryUnknown";
    public const string IndexerSigningRunning = "IndexerSigningRunning";
    public const string IndexerUnsignedRunning = "IndexerUnsignedRunning";
    public const string IndexerSigningOn = "IndexerSigningOn";
    public const string IndexerSigningOff = "IndexerSigningOff";
    public const string IndexerSigningBroken = "IndexerSigningBroken";
    public const string IndexerUnsignedShort = "IndexerUnsignedShort";
    public const string IndexerKeyDiffersTitle = "IndexerKeyDiffersTitle";
    public const string IndexerKeyDiffersMessage = "IndexerKeyDiffersMessage";
    public const string IndexerServersValue = "IndexerServersValue";
    public const string IndexerServersInvalid = "IndexerServersInvalid";
    public const string IndexerServersUnknown = "IndexerServersUnknown";
    public const string IndexerConfigChosen = "IndexerConfigChosen";
    public const string IndexerConfigFromService = "IndexerConfigFromService";
    public const string IndexerConfigDefault = "IndexerConfigDefault";
    public const string IndexerFileMissing = "IndexerFileMissing";
    public const string IndexerFileReadFailedTitle = "IndexerFileReadFailedTitle";
    public const string IndexerFileTooLargeTitle = "IndexerFileTooLargeTitle";
    public const string IndexerFileTooLargeMessage = "IndexerFileTooLargeMessage";
    public const string IndexerCheckFailedTitle = "IndexerCheckFailedTitle";
    public const string IndexerDraftValidTitle = "IndexerDraftValidTitle";
    public const string IndexerDraftValidMessage = "IndexerDraftValidMessage";
    public const string IndexerDraftInvalidTitle = "IndexerDraftInvalidTitle";
    public const string IndexerDraftInvalidMessage = "IndexerDraftInvalidMessage";
    public const string IndexerSaveConfirmTitle = "IndexerSaveConfirmTitle";
    public const string IndexerSaveConfirmIndexer = "IndexerSaveConfirmIndexer";
    public const string IndexerSaveConfirmServers = "IndexerSaveConfirmServers";
    public const string IndexerSavedTitle = "IndexerSavedTitle";
    public const string IndexerSavedMessage = "IndexerSavedMessage";
    public const string IndexerSaveNothing = "IndexerSaveNothing";
    public const string IndexerServersReloaded = "IndexerServersReloaded";
    public const string IndexerSaveRejectedTitle = "IndexerSaveRejectedTitle";
    public const string IndexerSaveRejectedMessage = "IndexerSaveRejectedMessage";
    public const string IndexerSaveFailedTitle = "IndexerSaveFailedTitle";
    public const string IndexerDiscardTitle = "IndexerDiscardTitle";
    public const string IndexerDiscardMessage = "IndexerDiscardMessage";
    public const string IndexerDiscardAccept = "IndexerDiscardAccept";

    /// <summary>Every name above.</summary>
    public static IReadOnlyList<string> All { get; } =
    [
        AppTitle,
        BusyRefreshing,
        BusyRestarting,
        BusyStarting,
        BusyStopping,
        BusyStoppingTrial,
        ClockMessage,
        ClockTitle,
        ConfigCheckFailedTitle,
        ConfigErrorTitle,
        ConfigWarningTitle,
        DatabaseValue,
        DetailAccount,
        DetailLastExit,
        DetailProcess,
        DetailStartType,
        DialogCancel,
        DialogClose,
        DiskMessage,
        DiskTitle,
        DurationDaysHours,
        DurationHoursMinutes,
        DurationMinutes,
        DurationSeconds,
        EnvFileChosen,
        EnvFileFromService,
        EnvFileInvalidTitle,
        EnvFileNone,
        EnvFileUnknownMessage,
        EnvFileUnknownTitle,
        EnvironmentInvalid,
        FailureExitCode,
        FailureInvalidOutput,
        FailureStartFailed,
        FailureTimedOut,
        FailureToolMissing,
        HealthDegradedMessage,
        HealthDegradedShort,
        HealthDegradedTitle,
        HealthNoAnswerMessage,
        HealthNoAnswerShort,
        HealthNoAnswerTitle,
        HealthOk,
        IndexerConfigTitle,
        IndexerHealthOk,
        IndexerHealthStarting,
        IndexerHealthTitle,
        IndexerNotIncluded,
        IndexerStatusFailedTitle,
        IndexerVersion,
        IndexerWarningTitle,
        LastUpdated,
        LogFilterAll,
        LogFilterErrors,
        LogFilterInfo,
        LogFilterWarnings,
        LogsEmpty,
        LogsFileTail,
        LogsFileWhole,
        LogsFiltered,
        LogsNoFile,
        LogsOlderFile,
        LogSourceIndexer,
        LogSourceServer,
        LogSourceTrial,
        LogsReadFailed,
        LogsStdoutIndexer,
        LogsStdoutServer,
        LogsTrialEmpty,
        LogsTrialIdle,
        MoreFindings,
        MoreFindingsMessage,
        NoAddressMessage,
        NoAddressTitle,
        NoAdminMessage,
        NoAdminTitle,
        NoStaffMessage,
        NotAvailable,
        OriginUnavailableTitle,
        PendingMaskingMessage,
        PendingMaskingTitle,
        RestartConfirmAccept,
        RestartConfirmMessage,
        RestartConfirmTitle,
        SealFailuresMessage,
        SealFailuresTitle,
        SealKeyExpiringMessage,
        SealKeyExpiringTitle,
        SealKeysTitle,
        SealNotConfiguredMessage,
        SealNotConfiguredTitle,
        ServerMissingMessage,
        ServerMissingTitle,
        ServerStatusFailedTitle,
        ServerWarningTitle,
        ServiceNotInstalledMessage,
        ServiceNotInstalledTitle,
        ServiceOutsideMessage,
        ServiceOutsideTitle,
        ServiceQueryFailedTitle,
        ServiceRestarted,
        ServiceRestartFailed,
        ServiceStarted,
        ServiceStartFailed,
        ServiceStopFailed,
        ServiceStopped,
        ServiceUnsupportedTitle,
        SnapshotRecorded,
        SnapshotWarning,
        StaffSkippedMessage,
        StaffSkippedTitle,
        StaffUnavailableTitle,
        StartConfirmAccept,
        StartConfirmMessage,
        StartConfirmTitle,
        StateNotInstalled,
        StatePaused,
        StateRunning,
        StateStarting,
        StateStopped,
        StateStopping,
        StateUnknown,
        StateUnsupported,
        StopConfirmAccept,
        StopConfirmMessage,
        StopConfirmTitle,
        TheFile,
        TrialAddressInUse,
        TrialConfirmAccept,
        TrialConfirmMessage,
        TrialConfirmTitle,
        TrialEnded,
        TrialExitedMessage,
        TrialExitedTitle,
        TrialFailedTitle,
        TrialIdle,
        TrialNeedsEnvFile,
        TrialRunning,
        TrialServiceRunning,
        TrialStartedMessage,
        TrialStartedTitle,
        TrialStopping,
        TrialTitle,
        VersionDiffers,
        VersionSame,

        // Settings page
        BusyLoadingSettings,
        BusyChecking,
        BusySaving,
        BusyGenerating,
        GroupServer,
        GroupSecrets,
        GroupStorage,
        GroupPaths,
        GroupSeal,
        GroupProxy,
        GroupMcp,
        GroupAi,
        GroupLogging,
        GroupRetired,
        GroupOther,
        GroupSecretsDescription,
        GroupPathsDescription,
        GroupSealDescription,
        GroupAiDescription,
        GroupRetiredDescription,
        BadgeRequired,
        BadgeToolsOnly,
        BadgeRetired,
        SettingDefault,
        SettingNoDefault,
        SettingOptionDefault,
        SettingOptionNotSet,
        SettingOptionUnknown,
        SecretSet,
        SecretNotSet,
        SecretPlaceholder,
        ChangePending,
        ChangeRemove,
        ChangeNewSecret,
        SessionSecretWarning,
        SecretReplaceWarning,
        SettingRemoveName,
        SettingGenerateName,
        SettingUndoName,
        SettingSecretBoxName,
        SettingsPending,
        SettingsEnvFile,
        NoEnvFileTitle,
        NoEnvFileMessage,
        EnvFileMissingTitle,
        EnvFileMissingMessage,
        DescribeFailedTitle,
        ShowFailedTitle,
        UnknownVariableTitle,
        UnknownVariableMessage,
        CheckValidTitle,
        CheckValidMessage,
        CheckValidProposed,
        CheckInvalidTitle,
        CheckInvalidMessage,
        SaveConfirmTitle,
        SaveConfirmMessage,
        SaveConfirmSecret,
        SaveConfirmInvalid,
        SaveConfirmRestart,
        SaveConfirmAccept,
        SavedTitle,
        SavedMessage,
        SavedNothing,
        SavedRecorded,
        SaveFailedTitle,
        SavedInvalidTitle,
        ChangeWarningTitle,
        HistoryWarningTitle,
        RestartBannerMessage,
        RestartNeededTitle,
        GenerateConfirmTitle,
        GenerateConfirmMessage,
        GenerateConfirmAccept,
        GeneratedTitle,
        GenerateFailedTitle,

        // First-run setup
        SetupStepEnvFile,
        SetupStepSeal,
        SetupStepAddress,
        SetupStepService,
        SetupStepAdmin,
        SetupStepFinish,
        SetupStepHeading,
        SetupStepAccessible,
        SetupStepDone,
        SetupStepNotDone,
        BusySetupReading,
        BusyCreatingEnvFile,
        BusyCreatingSigningKey,
        BusyImportingKeys,
        BusySavingAddress,
        BusyInstalling,
        BusyCreatingAdmin,
        PathRequired,
        FolderCreateFailed,
        NoneListed,
        EnvFileStateNone,
        EnvFileStateMissing,
        EnvFileStateReady,
        EnvFileStateIncomplete,
        EnvFileCreatedTitle,
        EnvFileCreatedMessage,
        EnvFileCreateFailedTitle,
        SetupNeedsEnvFileTitle,
        SetupNeedsEnvFileMessage,
        SigningKeyMissing,
        SigningKeyFileMissing,
        SigningKeyReady,
        SigningKeyCreatedTitle,
        SigningKeyCreatedMessage,
        SigningKeyFailedTitle,
        SigningPublicHalfTitle,
        SigningPublicHalf,
        PublicKeysNone,
        PublicKeyLine,
        KeyNoExpiry,
        KeyExpires,
        KeyExpiresSoon,
        KeyFileMissing,
        PublicKeysNeedPath,
        PublicKeysTooMany,
        PublicKeyMissing,
        PublicKeyTooLarge,
        PublicKeySecret,
        PublicKeyUnreadable,
        PublicKeysImportedTitle,
        PublicKeysImportFailedTitle,
        SealCheckFailedTitle,
        SealStateOkText,
        SealStateBroken,
        SealStateNotConfiguredText,
        AddressSavedTitle,
        AddressStateValid,
        AddressStateInvalid,
        AddressStateUnknown,
        ServiceInstallConfirmTitle,
        ServiceInstallConfirmMessage,
        ServiceInstallConfirmAccept,
        ServiceInstalledTitle,
        ServiceInstallFailedTitle,
        ServiceInstallWarningTitle,
        ServiceEnvFileDiffersTitle,
        ServiceEnvFileDiffersMessage,
        AdminStateUnknown,
        AdminStateHas,
        AdminStateNone,
        AdminCreatedTitle,
        AdminCreatedMessage,
        AdminCreateFailedTitle,
        WordsTitle,
        WordsAddedMessage,
        WordsResetMessage,
        WordsClose,
        FinishConsoleReady,
        FinishConsoleUnknown,

        // Staff page
        BusyLoadingStaff,
        BusyAddingStaff,
        BusyResettingWords,
        BusyDisabling,
        BusyEnabling,
        StaffRoleAdmin,
        StaffRoleModerator,
        StaffRoleCounselor,
        StaffStatusActive,
        StaffStatusDisabled,
        StaffPasskeyOne,
        StaffPasskeys,
        StaffEnrollmentPending,
        StaffEnrollmentExpired,
        StaffNeedsReset,
        StaffRepresentative,
        StaffDevSeeded,
        StaffLastLogin,
        StaffNeverSignedIn,
        StaffCreated,
        StaffSummary,
        StaffEmpty,
        StaffVersionTitle,
        StaffNoAdminMessage,
        StaffAddedTitle,
        StaffAddedMessage,
        StaffAddFailedTitle,
        ResetConfirmTitle,
        ResetConfirmMessage,
        ResetConfirmAccept,
        StaffResetTitle,
        StaffResetMessage,
        StaffResetDisabled,
        StaffResetFailedTitle,
        DisableConfirmTitle,
        DisableConfirmMessage,
        DisableConfirmAccept,
        StaffDisabledTitle,
        StaffEnabledTitle,
        StaffUnchangedMessage,
        StaffChangeFailedTitle,
        StaffResetName,
        StaffDisableName,
        StaffEnableName,

        // Seal and records page
        BusyLoadingSeal,
        SealStatusFailedTitle,
        SealSigningRole,
        SealPublicRole,
        SealKeyPresent,
        SealKeyFileMissing,
        SealKeyReadable,
        SealKeyExpiresSoonState,
        SealWarningTitle,
        RetentionValue,
        NewestFailed,
        NoFailures,
        CountedAt,
        SealStateSealed,
        SealStateNoKey,
        SealStateNoAddress,
        SealStateFailed,
        SealCountAccessible,

        // Configuration history page
        BusyLoadingHistory,
        BusyLoadingDiff,
        BusyRestoring,
        BusySnapshot,
        HistoryDir,
        HistoryEmpty,
        HistoryFailedTitle,
        HistoryEntryWhen,
        HistoryEntryFiles,
        HistoryEntryVariables,
        HistoryEntryAccessible,
        DiffFailedTitle,
        DiffHeader,
        DiffNoChanges,
        DiffFileAdded,
        DiffFileRemoved,
        DiffFileModified,
        DiffHunkHeader,
        DiffAddedAccessible,
        DiffRemovedAccessible,
        DiffContextAccessible,
        RestoreConfirmTitle,
        RestoreConfirmMessageServer,
        RestoreConfirmMessageIndexer,
        RestoreConfirmAccept,
        RestoredTitle,
        RestoredSetBack,
        RestoredRemoved,
        RestoredSettingsFile,
        RestoredNothing,
        RestoredWritten,
        RestoredSecretsTitle,
        RestoredSecrets,
        RestoreFailedTitle,
        RestoreRejectedTitle,
        IndexerFindingTitle,
        SnapshotDoneTitle,
        SnapshotNothing,
        SnapshotFailedTitle,

        // Indexer page
        BusyLoadingIndexer,
        BusyCheckingIndexerFile,
        BusySavingIndexerFile,
        IndexerMissingMessage,
        IndexerNotInstalledMessage,
        IndexerOutsideMessage,
        IndexerStartConfirmMessage,
        IndexerStopConfirmMessage,
        IndexerRestartConfirmMessage,
        IndexerVersionDiffers,
        IndexerLogStdout,
        IndexerDirectoryValue,
        IndexerDirectoryStarting,
        IndexerDirectoryUnknown,
        IndexerSigningRunning,
        IndexerUnsignedRunning,
        IndexerSigningOn,
        IndexerSigningOff,
        IndexerSigningBroken,
        IndexerUnsignedShort,
        IndexerKeyDiffersTitle,
        IndexerKeyDiffersMessage,
        IndexerServersValue,
        IndexerServersInvalid,
        IndexerServersUnknown,
        IndexerConfigChosen,
        IndexerConfigFromService,
        IndexerConfigDefault,
        IndexerFileMissing,
        IndexerFileReadFailedTitle,
        IndexerFileTooLargeTitle,
        IndexerFileTooLargeMessage,
        IndexerCheckFailedTitle,
        IndexerDraftValidTitle,
        IndexerDraftValidMessage,
        IndexerDraftInvalidTitle,
        IndexerDraftInvalidMessage,
        IndexerSaveConfirmTitle,
        IndexerSaveConfirmIndexer,
        IndexerSaveConfirmServers,
        IndexerSavedTitle,
        IndexerSavedMessage,
        IndexerSaveNothing,
        IndexerServersReloaded,
        IndexerSaveRejectedTitle,
        IndexerSaveRejectedMessage,
        IndexerSaveFailedTitle,
        IndexerDiscardTitle,
        IndexerDiscardMessage,
        IndexerDiscardAccept,
    ];
}
