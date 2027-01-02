# A session service whose needs are away never gives up, and waits longer each time:
# 2, 4, 8, 15, then 30 seconds. When it starts again is for `Restart` to say.
{
  Unit.StartLimitIntervalSec = 0;
  Service = {
    RestartSec = 2;
    RestartSteps = 4;
    RestartMaxDelaySec = 30;
    # For the message after a healthy minute, with which the waits begin again at 2 seconds.
    NotifyAccess = "main";
  };
}
