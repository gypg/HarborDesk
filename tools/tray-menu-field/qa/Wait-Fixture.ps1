#requires -Version 5.1
param([int]$Seconds = 10)
# Hidden QA child only; used to verify the parent kills exactly its own Job.
Start-Sleep -Seconds $Seconds
