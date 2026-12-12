"""验证/解压 .40 的936成员源码ZIP，或在Windows以Rust LLD和独占Job重建。Python3.11+。"""
import argparse
import base64
import hashlib
import io
import json
import os
from pathlib import Path, PurePosixPath
import re
import shutil
import stat
import subprocess
import sys
import zipfile

ZIP_BYTES = 4251553
ZIP_SHA = "03b33ec7829cb14072013f8c40f4f440ba01aac7bd4339b2fb50bde92d874f96"
TREE_SHA = "d01bc7e2c10d2ef8757ceeea3ecb790ffc2b16f7d50491dea9ec899864b0a255"
FILES = 936
VERSION = "HarborDesk Dock 0.6.0-preview.40"
TARGET = "x86_64-pc-windows-msvc"
HELPERS = 'P)h>@6aWAK2mlqOj9su&)@GXq007qw000R9003ieZf0p`E^v8`S51!_w;8_AuON6RM(ONyH2PX?p~FV2*b8qYM_R{4Q$yek-;rpINP(oZ+873$v_^AiQwJ$}uz@y3;q;KeMbV-OwrT!Mt=;65zfh1f`dl}N4g%(VA3pEb!x<7|?3V*{_0PY3^Wx8o-+i?B@|TM*o-ZDMarN|9i)R;$7f-*r`0VAs|MT+84;PO=Up)T%;`v8c7oYz3(fb%<hm9vfYBVHjn6ha3cwY(bBvOpgglOYHx#Kp`!zD;*q8;b$R=0QDX`=?hfnW85y@`YwgEPMz;H9&F+WOh4LEI!V67mSt2px%dgfRLs$}!IChrL#RgKZbP&0eZwr`@{S@7+8!;9@l(Q4|A^O07~V2c%k}B&<}D8ilY3<yy5^r1c;UqqrU=^#qat5+LPj5Larn7-FY$a<n1~>kvf{l>>kz*@rNWYEY?`ViJe6PU9#l*OPJ;>Xjr3X(^1#rBXS8pi0X@L<q%BuXCr{Z1qpOt(GCAK{1MJ5XQxThLG&nDzz8@ND1PoRu7US4x?f<snJSMt`{kgI>h_+`hK+>1*VD>;Ty*%tsZKida3F(PY!#%?MC^{RK%mZj1EBivvO9{55YA%?bB}Oq<?&5kZu?RMGqA{6b3=b{+I24#Y3-2!Uy11!XWTaB`gMowXI}rrC`5M$fo&2X$wyCq|?0BZ{BP*Z<$nYo0MadB$Cq<l!rLcYz8P6TuYHEL^wr^@0~GD#TkP6gvoR4G!IW&?W4o)E)z+CQzA1myLQMZ1-?sb7;c~5>9%$Va<qyi09Qky5m2UuJU|2BAc+Qw*q98!L$MSS4-w9VCYlMJg@gGdWiiv}cKZfWWCo_^ciN{%oxAPbWW|(gD$e*GCFg2cztTdI0eo-nr-!{;uU{)(6E%v6JU~o|)MlFRArBFHpTxj5N>VZ~W(9Hv)CRdPrjnBs#VHU8^rz@ukOHZ5rD2Q|Xbn<fr_;T0*gpPwYaP_Zi)UY7e)8+f-~a3C;vbiPd35=w=ZhD=x%}YCcV9hyi*&)hJ0761ppf=sqCg#>V%<XtOJVgKt}0%dsvg1)y8gqlBx<-sm6l3bF$Eq<goJ?<Q%?J<8V`_`Q}}<Jj8CSzPeF~em|S0!u(_T}=tt)o)UF#n#0AH8!-)O?wtKBPgm{Dx(1y-Egqyi8SKcl8TEN5vTKhM|>1||=n@iEGpxf&55bnqU;p|;lMcbL3hwy18l_g+HPY<1D=gl_{+jc8Iz&%Z*-YW-wJf`>nVeBE?6=@ogc(hllugzQi&6=^X%s!j7nZrijb!X}966LMi1m`A8w{%})+-mtXQrqq=xV2=Ine#g1#*B6eS9^H_zqDD>72q1}_C$AxSHs*`v9cNBHDH%`M+ZB^xdb-wxy5F?L$#%shmPY=NDv30t{8bp0#Sk&4r~CHATBf#qwLZABw-5B+a#SrOG+W#d_m4b*#MMwDbXb7kf5iMFV8Bz8j`S5%>e!o=J|r<dNm}jIlbhI&zK(C<4b1r#RRyEWrPceD5SImGTz8-JCuDl<@_1cLpY0%UlsdIG7Wumin7r>G&5CxZzgl>A>gr~j1L-ks*`=}Ar5CL<Iupr;IGcpgz)KfJaKIV^VZC=1Fp;)il~^e#v3G6;338-aNP(CtK}Kmx9PezNL~QrGvHdtb5{zXSN&JhRGaPp&^{+Z+Vde|JgdiIeK|-)<l@(GzRdi_pb2VNw4a)Tqq|PR3dV@TdYS60^Kr`f$Sv3pk?{;b6Ro9dXiVpI-%iBXSTxn3u!n*I`Vk7|<sjIWG{Tn`Pp&?BZ}H@_Z$JL}^26ufef89wJC&B%0M?nX#2#w>UjMk)ZQZcpe5L#5TeVTlx)<-*lqICuH%E)S1w{2HLb179xQ7~RC2p!XBgosWC9L#iDpT8v&poSQD_04rfo52rX&5WFP<Zv!6-<aET1eG!v1hjN0WK7Lt2J;lr4^QQpGZNcvF<aY6sFJJ+~6UR(mbh&6e2;5Ona#yRJltS`U%1_kSt+9edEUkUjm`om(tB!Z3k{y-oX>16i|H6jyku^Kq@9UzK0r(<@F%DLTrF+=^146aJ(MU2G+E93u+JM24F|C&OJXOi+JS29B{!b$vI#S{d~t;ru_1;9na92Mj1eUq3{sSu4XSU{<`@1y~_{&uz2>zZy!BcUdn!Z_4%iGOBptx^FL5a0|XQR000O86{U<_)MWE$O%DJ7j3@vA5dZ)HZ+C8GWM5-%Zgg^QY;!Jfd9^xga}!sV-~B7@^i*xNJe?j%U?xSSKL8d%8Dmqn7^X_4>S}dgSvPKVtNLD9_B^WWY#1Pzn7{xbI3(;Q1I32dOx8m%kRKDZWPjSfFm>*|{ZLCbq;^*yY^(dc?s=bcttd*k`7pftS?~Gv@Y!ATfnWb=Z9V+w-v_sMb{{|8{qfG=!R7GU#^C;Xf9q2J-p1aS|IvH?Xz<0yy%+bx>+9&$x!GwHZhp46w%*^q*k6D0)7nRhqD+uh+YcDB*=ie8WKm>KGy=aBJ&>=v#ESvC5zdFy_oBajD$v>%Yr3Q!;hnKqGXkNjH2RY@18h0OTZ|u&7M_rdeXl_lBLXL8jx8)`=)~M?WqxkPEKe_Jh&HW>3A##kV5Sp~;()1n4N(@Tz)&^K263@z=JWtl-(ALPPH$TQ_89s#QfQ|Qq?KGwF!U@&mT|;zzT?3mk6RSacRUSE&z<<KhRU<%2Xn_Y)DC<bQ))VxS;VCpq8jorb~M!S7;z^i-Y-?mO8InY0U3zub>cZH)qkrY<$cV~2;>TBVXA1Ts~?}6n}Oe_j?GTbl(Y#n`k7R#wti-=JX<Nvt6lwMd8P#9b2T)H4(D<cmD2p_^6arn3FOQ2tl*$UJd5EE{Q6w|Lu|8gY*AM~Tb`}tCe9rzSIqMCOesz0tcH|x7GWp-pzO6ftn9d$Q<*+DH$Od0hCj+pOiVbq5vz(g*kgpPs!hvtT%0?~j|ryJ5G8-W$UwGk2iRiR?0CfX9c<P+jRp?XL&e`5c{dkRmftx(C|#xcnfbXBrG*8veEQh?CCNcUc}>!{_4;an8!GV0<us&-IO%`>b@=a_yH9q)&70vj&vw86RuNRe4Jk5EHPN)1Lk&MbCL$gREN>C3hjX<=gxKCO^GP-0$^<F{R8Bc1LU{2`xbvcaYkTk3_hSSJFzW;!a)`}T(y|t@5j!_``en=Q;FNpkMxBSNl=vQx1z>NeT!?DEraRqJWU)DIF$~U#-g^%nD(29iPzqqi??&&zqPA;M3c;bu$dGmfOPeO~2s2HUVz;3ohXmMWez3~J1-NS{z&0jrrlF=4I3~rm?>W>c9?nZL@S&YH4%D0;lRJQr&=P!_ehXX(SnCoBf*c+zLqK|K$svJ?R|sXMzhqQ`4o=8$eC#djowj2!te#yc&7YZ{125pJ2MRe2otis6@_l-~{JWCDSvUb%#$)4{e*pT-vC650LbZ6bmJuSYA!H0GY$By{>@gfjosU&w1dt&QCJvC1q+lIP9H=9_HK~)8HVN=JBD!PYmhT}0fhxxVP-X=zD}c0Mq-f3(!2J%39b=3zLvSo0i;FnGj&ag*=>Zyt&!X$sE!QNFz03}ckP@+EumRIV!{Xc{>P?-Xs*IOOsf|_1c&rcoy2+w6El}&e@2W$2T^Pr~bV>ivuWP7Kgw!94O50Y~lfj2qu!gK)k*0)(Ow6kzwp!p)k&g(x1Y<;AKX7Oju=O@^YSlt5GTKOP=Ri$a;Bq6X9g-jsylW9=62}#4)=--`DY2u3Dg=pQJQj;MwM1ZWGz>7HSH0zXKJz_dr+kmsXVtY@b;ml2;!>B?j2toys2s}sXUpN!FZx>#!^a!_i&w*oUxxQDhZ{E)4IRp-j|PHN72#KK3X`8ldMr0(;CDPn&B}z{i3HZrk(3=B-(E`0m@y!x5CmP%Ng0qM0O+vg617T1FyC04#6%MzT9{I6F|r7}(@={pYN*>b@)~m6MmlHz676nog;#FGN(!%T^dEf-746R5@amKBlLx;Jzqz@4|D(Yt+x@lm|9N?*_v4rSjrGFR;QqD#)}_IXjsE7n{-w*|58JzspN6k)gpcp;-9Ep&cB_AD`=_;!VpgO9a-d%rD8EuD{3ekh9l}yE(IJM!2jMfC^1B{(I8^e2msTz1QnqfJ&_I|>&1w5Pn7_o^CW<|0l&^-08Y)cX^ZBGH5jA{#cC0G$2vn)*R=W*Ec{3m%8=Q8%<1Aukwx}UV3pHTJ;5o!!%CrU8wb~RX_4jSuGbJEzc>E>kVTO$^>^OLIDSUl?cl&(**0yY8Ql{ZrlxpNBk9rvXEAhVu@d$02c%_YP20dPs86YUcGw?&1KaD~$KR#u=IbXbewxB$u#-s|-%k5rxIQV#bZ*48S@IoFx7BC?RjV&_bUN)mvs^b;H048P=`3XEsb&i71;Oq4<ZKKRfQJVHF)(I@v1k$|U0UZ)%0!4#(jFXmj7+XU*bULfO!DYZ<_8}xpCqz*^-}?g&d<B9!dW8r@v%ZHBb}5dZ?k`r$Vs;ZdM(PkeIqXj}1!x#COxD2zY*&>u2c<Tu``+^_gYW*P<VO5fX4SOY#;!V*Z6vb3&cPGsPEoh5HtWcCBvs@!H2F4RG1344^MkAZh-k74NZ5^W@c`3~3vpFVLJcM$!5PLNDMPhzv^Jc;#S6XRc4#vd8=R`uMF!s_s1nMvT73Ai9J9X4FwG!vGrHJQ1FM@u@1a7zco<FcUm8;OKHu&?{_ow_*G07M{&=DH{FA-gS5qOBoF&S=fz{O=%)?XZu*N&@zC+2PlG7;*NL$Uikmoa$v}|4CIewR_%Y>4;i%s8iSH<+9Atn6mRd45;!HwI!=a<9HC%gC82M=$BoBuhQK!reAha20Va<;hDW~<O&s{2Xjx3OnR=|GfdnIt6W?OX{TeI9N-P%`+I>#Bj@)fX{Sm2`?xa>()=l)M~@A`J~c2W2WElcw|+fB4YNak$^4Qn?6W3PbO3T#Ejo_xuVpZa2P9$<5L2CbpMM&<*q3`zqy)&Ao<{-m9(N^Dl(+4DNk5Qu2lgL5t6gkqiduIc_C2I#1#t@Pn*5#V}=Co{im<+?k#yCMAi;HH_u>ZDv}*VyA^YM%4h8TB1L}E7<NZs}99RtjElu2#;1Zg!h~f{i#-oYYkrg!bl-=2Y}z8PuQ4ryvS^zH@=DtA6=Do^TmJlc3$mWxDtMIMQTsfKF)6LOlj7X`yDmEQpgv0iz5a;J}M+~L?tuJp?~Rm_;PJ{v%)2!ekZUo)osgl>lU=#dVpPQ0cp9X;?OPJs`GJKY|YdZPq7k=Sp(f<LW^p*z|V=m5MPA*#<Iek@#<Rm?5<ese&E-opwVoFjD1&Wa+3zi7fCz?D>sxwpu%Qi5o(N>jc3@1MOEQzC#9Ctsnx=;R#6jwNyRH*LayaC1gOH7*n`loP$3}>FxC7%Bsmy|C>*V&3v{Xli0sQpgu%t_z3Z?07jKFjx_fUUuF4`j<k-mj<~DH*?%c_tjkM;Bq^$V?StOpJST^feuIXAG&u-$t^aHbny^b=jC4m?h=9PVx?YCN%=a??>u(^x_(jeH8?}pm4eHR#9|0Zo(#i=6(ZCYtvX=rjXvQ*lwlUA2+j?(jU8cO6P=_%<ELx3g}(-oo$u@7|HBq5d^pyFD^S&9rqJPN86nI{?X|F@worpxg5gTc2q!}AyS4R{u;Ci!%HJpbRtbVewsMOzP&nEsjZn$qaoIPtO}d&0^65{4k#AfDyADXqlGFXk>R7j-U?<-n~wz|3~3!Ea_#Ti^!V7o<uTVVF0Yu@WO{Hr$(VYNH)d_Sk|5Y4EJVzwjKx#Sl%s3U~m)D-H(-y9fwqE(91%0g;Q!CRNOMAhw1S*u-D^Dtvsm_xf`G#?!qEn=+XsOCO;demzhFhLRAWyrv5_vPp{?7{0F|UWA$`=Z(Sjh5(ZUrJejb#lbR8YP&RpoGkh7-h`%E5CXNxdo@L*QgQmhvz<%^m6`%UY~N#n4-U$Eht!3f0FK@RILE6h(IX{wUlKj5D#d)hpwy}gmrjAzBJX2BIHfdQt|Z%gY0wC9s+iBG5naC<Bieqe?$`a5gOCevL{9wS)2{}9{i^@z{oc;@;Mq=i_wpD8!L-<RiA|WhYD!Z$CXp*Zmr$mTXe-mxb1On|F{x*@Y13yTwjApWz7OW1I^05?F3q0J_GbVPA4V)~ASI>S`s~aGZc97|ugG8r_f_F`wNT7yNG)ina0vc@eO5k~igyq{7G~k>aW0P#fYVFGcE`(X==erY<0M9)r4s`=^TgcQ*@_BaNgBwUZ|~j@{Tok*%p_FRrK5vs+o#FB9;cQ%5PV##j@<)pD2r1^hG!QkXr=UfA*TjBG(kt>S&aXggEJq_=QGI6Vxl5)A`6vcl~S6@7!)|y(1MUSe6u4-l&2GXn3p(nga4E@>%glM<PZuChg>KM`Th-o1Mq1o`{Ld7x-c_A`(3$X;0CP*ez&R+xbXl($T3d_RKCU=Kpr~6Hd6&?2&M{!VtQ7D&_0k*VGN-nCv@l#A0PW)|1*5KDLhAvBSW4e7eZ2~>Y-Xyi8P|rIQ!(~;h~qXXjoedU;Q9B^tT=k{<c2&>w`4mKTZ{<xG+;i{__z3dHB!hJp=vmpkozle-^2`_xiGseem+d-n}1`{gVsD%w%{al~*(|VQ2^*OSiY1#C75zK5?o%Gp(jzQ?d(4&;Zp-v&W9ll%~Zq(CXmM<Nntd`Zq81x4sj}6SB_clflcIyRSc!Qi=#VAhx(%6WN5pnLsF<;HxrQw;U(Hl==--;N{Y$>v%dpwGa(_0ltFaQ^JLRxgDODcNWQFkE_jgiM=$Uv;P-uZCu*B_E_pE_LH$EKRK0%=TmIju0Jef;CC1{lx_=NQTTU_NeF!^r;VYxer#RI3=?qkM=^77!|J$9RX9UI+vL39-&v})ToUUY7Ij-=bA6HbPXNUWFI}Y!N5YCm3Z{V3+>~EAnLm<$GqT`4yu{}l9=*I^o-5Bz&z%#;O)CBQf9&0Q6kh!_yZnM{oACpY-uBz_Oi6bMt*S-YaHp5q4aWlw2zxYJ==fE`hz0Vs=-#0?^)3XzkoO8)m-Sv>9_(E2fB9AK#b3hn+r6EeGBxm#DCNswFQKlH_Tpzb1GG=E?Rl3oY=wg?&mA~_M4IRz?Ie4-F;*M=V`s3lzt!H-V)8$gtPaH{Uu*s>t+Yl?R}gvp&1Zw0?z1KiGz65P<&sq@D>5Hx)O4do8WIOqIK&xlSjH-ibK<`K#Yf@#R{zHLgPo7VtDp9EuE5n@cHz9Q>I9vMe*sWS0|XQR000O86{U<_XdfU7Bo+Vw1x5e>5dZ)Hb9HcVZ*p`mZeet3c4aPbdDT4cciT3S-}P6Z+_(G4hG8XV)Aq9Ey>o0OaqC*HEpP6gs>er>kcF5cSOApl?c4wT-V6W|q$nr7z58(b;79~8m>JA(4C8s;Y+urxeE4{EPIyH{su(Zj-$*T~B)lx1h}uxHqh-zo&52ZLnWrLuS+JEz#S{7El*qcOxKNSjd84)9TaqN}TGfIk31M3pB57H2r9qEI=2^x|MITkcR?QRjR8dJ%Niq${JTSw1RyGs%cFiZrOZ%Nmy{t;rreG_(?mAT)J4HT8`&F?m9gXCZj9`AmN=b$C$03nQ_^`%Lk~J%6k_3^Uk{3Jb2T_#@S}O7l@eJ8s5H!HkGGFmWz)y}wC8c>t>Qb?S#6(7d{#G+VLn5Pn%2cxEVst(``-#NF`;dwi7w1$yL>FaFD_Z8XROdW{--?PfQ*1}Q(Z$*9>bAE4{wQ8uWW1EoZsLvRr?)@7J-z8oo2T+&m5OUYcZ}|%bGoAiueP*Qxaj?Ko}6BtO>gHjSSh0wD|25)cOmiKQ*~NqR4OjKknAH67Wdz~i>rBn5Ux*erdRWU_1DO@gVlP~#reRB^Wy$YiQ?ki3rQAb2`g2*YI=3|b8`0K;__hSw5+#h8&>2WS()>_#4X>>W|!^OGCF$;zb>y&Z%%&>Mi*DfkF&Qfpr1nGUC3*}Gb-gp`6FL-!JJ;5Urya`S#&+SxSCIId_5}&MzibbRdR84eRsf)Sw+i>vZ|FiIj;-z{NwEA+}#cz1f$v8AE#&Y<l^exY=B*Nl8V{t6V22`x#nVv%Jy*(ZOhFO8T!EJj<Y<e9AsSjG&;d({^4eNdY+t5Z-1K4t_M(>Zv;*AXNU|&XLmOsFo}lMKZ5sEoz(&aM}xY^J!kFZ?CkV1d3Q6N_SaqVEG^y%N_(5?Z^7vH!}Ri!#3YM8vhw`$()Z+s7R9R*F9f@n6sc4R6@rU+E@~Q#PH*1-z1;+thr~PM+ihCrm#n07ek$&Fz;2gQm)9R}=Qn|twKMqcj+<i$f)Q#=i%hBVqVR&zFL%?M|4OcJW@ppe+jje_c}Tn~^-E2~lXKQaT9M?-+12|mKk@#V-|6KpCHN=^Mx#+q*MvT%nM!E6V}h4pL6TL$vj=~d7B!W@8{Fnk<XW&@s;CiwNLJ~-L}yVjD$%WEd|MS%QR2Xg$T=q^S7b}YJvE^CmMKMZ!paR548HwxO8AZn!E!3eD$O1UD-|b9kyIh<H7nDCoL*m$6|cc(Jw*r%%(9;rh0i1_!JTE)e?X%jkhIK+^LXbxe!#z8>>+NfBoAF?;^?pAc9^^%JF@12JcMKiPc(NTrs!7sK@bv;mAkZHxywl}K(I)APGa)=LsVB46@KvMS#bZvWrC_&lyIDarivzY$ugePWL2-%RQP~j^og_52kd~BK8}(LMRQ+o-=G@6>|e*fjy;e786BKFiI2&|Xf(=-R7!HEQMpxumG^!Y-6~OM5F{9JN!E-OxlBk*7QR=|@?LFFmhWyq%x>mENPKUbKC*4S?LXGk88@NDI9N6t8@+g&N|t?gUqK}mJDPWa!6p@5^&TE5Q@i}6GnITzPBaW=0ZaA|nkfCydPe8@(kNQ4RVOLaE%i5PnHLuARlN=g%tp&GeB7@mu&uF|e$Yz4hJ+&PI2H3aBqyN;pGB|%U;C?i9l+1klb~xK9tJM?o<);E(8APHQkUs2WktFws1ax*nX7soq2L+<8Mr}Bo*~TO7L(S0LQM89EhG)e<bVoPBLHHNINV!_Ck@*{WQemk2hB#|ERa!FaM@1Mh^OLy=NGKB=aKQcRQfEy(i(18N|2a<_rSR=4{>_n5Cb#eJjUb)4NJ3${6J1#e;X37(o&qjzKO9L&ycsMlvuDO>NW$#7HN4;eFt)|945E*s^FkfsQ@*{d0GZogmS7<R>+=og0hjgt9uT$9naPr<hbPz0tj3YG!L$LNdxllF&Vo8sC6i@IQ<5$F<Gaqpq5ESRg5PyxD2E5?O1QqK}ZXIOF@HJ$F2qBhZwiArx%mStI7DglaP3sjusLS1cM=Jd-pI`_1e{FiD0clw~#-}OCSQ3xS-{r{vPmf0KX0gHAQjPkVlYjS@d8V&1{tltqf_N3o50tAuZAfEYen<{F$7PI3{CM0KN8yn3y>lHsOMd_4>x!cE(?j4oEl#1oXmTK$k?lu*ZI*KA^!UaVFghLap#wv^OV`st$f(cl&R?At!CL)cQof5*$*>CPccSTfU=CSfi*^th^_XPf8@S5<IUn)kZrZ$x=yQLcUr`26<s&LK{J4U8rZH2HtpY>)m^9jIA+(X#hmXN4aNe<NMx+)0?-m8!sf@&E4%hxtzWCf+qHW&7-=?Q$>9l8B&uW@;l7d3mbop^#~I)`ZDSUk%n==)+C{iOeKjgX|WE;*NGWJ0i?xRo9#qHm*C#D#WO_WluvxsE*f4Kr4?l3zVCg)EO5nn;X^WC&{R_2f(ZgcR0q;0z9KOilV%JK1MCz=TQJ8MEh@X1Fl}O^jj^HKQSF$ZjNo@>h2-^k>?+C^&}9%fq^$$_fI#?kX7nlTP@xmJH-88*g=>!Cr6E3pmY&eZ>bVU~P|)tEJwGlnW4NCc)tkC><&l++JmyT$OmXoP5+n5?5j3N$Qhh;nrdo;6^YNEi1l|;CQqANb)DNsqHQ<i`kG2mv6TUWR5)<2y&_^a!!XILcuY&GUTJ9jQcl6gquQwSgWVOgBh(TM~i>8lE-KsQu@O$$m{jH{D1|DVHhm>)V1DxOg*&X2(Et9>j>kJI9=$Z>~s8tQ@a%0QEiSXxMKyrx5^}E^4^!?53?h0aM*UUfx&YbJP(NPJ>PnQFcUSYW4cMO^%t>_3FC=nn^zKRb?!RQZ-U=!mqsfUc$a#;rwV2!Yu9(x>6NJ_e+BEeE(sxZfCzU%WpS|4b%3Jq1fScYUvrA+V5k2Mz=&6BL4X<1jtglS>iM{;(0J-@q|CiCg-+}4l0rR8J8jebxIqwT?D8=5^>j`R-)dFu)Q1Q<h{?dA^I2Et?r2AXZKYGHJmK2i(>Y>A__Cmmc`%IPD>H>xRpq-_})f{09+;?l5Myokx98L9+bv&V)(R;9@|kU#2UdHLt@N$!z9cfmN&m7wVs{ou3G3OeR<8Rc|W)<qE#PprI7y4QZ51*CC~AaF=zy<W3N-;1Qmd99*?-+KY7v+q6r?}Dd79D;8>Ke}F5(DeB>Cu@u@Ep_b&SQeXqTV4tZFmjeDzhZd|(IUE>isd>|lySkN@=;Vm!Uel$W$fjG?XXT!rm7ZcfdR~*vKSM%uuwra`i@@EY*_mjRwStOme#p-W*dEiX$_UF#G|n=62IA(d0(w$ba9(}ytq1_ee`iWB*wsK)12J%(x%?H8|Pq--3ta>7m|~nF~pfRF2d6>#@>fL40K*A$#R<LEv?ILAyrJ9^NQsfz3v_`Y_~9MZeiO5vg9fe^qxsYMUw!*$EH_MF6y2X%UdC{sgf?e`#lWwbwiV>wZwknt2Rs1X`Ze<>f8eV_7r6ZaaJ1MK)~AWtqfo8sj{pw>2w#pPGzK9<M$QIgVvNbhPq{-4%r%ex@B^ks%+EuQ^)M36-<`5;%FR=Bak84%KMP)t9TreqKe0TbF3w}d-$t5zo#IF6Nr!@Fx|>~kOY7HI2ngz{P^y5KxiQ;IT?@JkVJFcNoj474rCIp5Th+Gx#DG0;eZdvs34M{dL5JjVN+oPd=Ae0h(=p)+bT3#AM-dy;2L7Gm9d4b*-7&l!&&|?Y-W#tXpvTu=82>kFLN1VtmOBJCNDL2Lh`K}jH58|hrV$zC?^1gcOsa!c%4YYVn^@;TQ{_FQE{pMRiQBU?0R-PKRl)by9PV9HIW7pbVq~c(o_SCx>!Nh8;u{QJv_!xwP@=X-%tMSq`?68Nc32*VlhxO>Xm^F$QQPF+Hj<g(0R97)UDkdoRd?^wVcp=GQ7wN8G<Iqx|U|nJ3es_1{SU1PRn@)A1qCD+_ZHB7HUX#OtMu$6X;RsMN$n*fgFT|g}F&cylq`5Ruwcsy9AXS_lTv#REJaqu^2DGYG~BZPIU50GZnA<eV{2M9(}B6rfA;T1B{|%<^3DDeL->zYaEfv;Wn*_IUVL`m)&?DCwN(SFJI~nXznc?kG0q74NN!Z15F2*m11lWl2=Z_;2_Uh004+T?EKGbRVTcFp_Z^T=T%p05qVp`1#H$udhb&Fd3XL*>;TX;GnU(XxSpf0(vlX&O*VZNNd^rA2W}qs#cK##T?JP$8IRlh2#EN)2sO77dME3ck)@q_>Oh2>r9}Z(nQg5jG^n&owsgCq;$I9dG!PSA=pV!3g(iZ^EUg+b?uHf6JM-C_s8=W7efzz07o~q6m|@N3<l^Vk_fz*)K=0AJf3nE2Ex41zTb~B7u985Dk8vb2-BPGvU{2PN2^dM}Bh6|BkP=wcp%tV|NBBk~2ChJQ0;>CkVpm36>Cle`!lcH0VGaSyPw=pi7<jfAFME{WI1WvgumBWk_&hsx@PW;H`3+*+VjsI~h!?QUvQ2UXO^akp%i0^x=>|A#YEk+i<t9CO{cS8G{Y9VA5Ts9hm1xm5>pN8Ks9<YGb2Ikk8JAABtndk%{SR}jXAJ2du%WQO6A72KtuFHHVK~6Skv8b(6<RS!zJ8uw-Svh6Vl#ew_ZFup4iRbq&JLENs~dL(6V^dx0M1&A6g;t>%{vljz}^sNOeWt!{Rluf8KAvEl@VZ(oXzg8=D5*em}KVuKqe>O51=t{t%fYsRYT_*0B=XjoIdt$NPE#pk*;X*jCDJC{cW%IuSu9s|5H;C>Rmz&Nk>`uH2`+}wO_E8DplI~Aeh_v>3rISGq6b8P+a*{4B3qNSpFbqAb3e|(h-Ac`P9iWOo_vwb8+tC0)`k#iSh5C7wLa;CShBXmS~*+LSDJagAsqd5g_E&{kSd4YdvT*-#NB+VH<sybx-=&ru4gDS`u&phypF^Ep)<CA0VJ62)<u<EQcy(Z1-CpT5AM}=6ZtW7=jRhvA}`Fc)477mV9ps@hBXNwOmGj5-yTvQj4xRdmRv2c%cc6x|HcUJtRo2&YfV6JAvSZi`@4rXk4`mDqhtU@Ty3+t2})(5P5rlLa*(8KK$-9B)~^oQvk2SW4&9Wx$tYic61nPKxo#waeND+AH28q^(N8LK#*<Y$H{bp;EXZb3trwk;Cj$D?0!?Q`%V8UQ45kFNozv@UoAK<$VtzZ;6biGtJ>r*Wc>L3_;4+JR)VIz?lUMk6e!D|5Svc}*aSy5{?yyFOWP4~0x|mQxM|37KUzt#klxShnxo<S|0`S_>jAsqb@txq;vP&R@aZspv!6`&n>M0q2<ceSMid5$7z5(+A|?y80iTw}gfvu}-MUnmX!wf+q=T2F1<jxp6l2*2gN_k-<~S#>4vtgvz}f^bW?Iv*9_uKtfCw0JgLDlw`Ua8VbQ+zCv3ari*Lo3T6jHiec=!m+WSXhkZl)u;qaH@^T2XuB1@t93-<SFl&kG4(=?=Y?Ju+^;I=-Rb7iDj=4gE)MvJXO?cZZ_!rA*DB2elX|IKdT&;Dzku(JVi>l^TjGvw~^y-bXjnvw1&#)RExX<;C>MR>Yc?HC*W=Ui!h2K%#9$X)kFp%NDfk8qoiMcKl972waQuadt@DwhnU!?TZF_5?XOU_V7^bmNuTz^M`~Iq^fz|zFuIMfGCA-3zBA+ZkN^XF!-AQHG6}aZ8p}`ay<=>sO6qHMAzxlM<r5+i5QhYfdU}1yw?MQTQt$Ti!H7h(0MHoLp;caB%&u3IBHJC3Wdl}APg}H+)F+aSyr5t=s*3v?k&g8So^~lSya$9)UC4!S}mYn(2NLBP#juurTDhrZWH}{dY$0xTj&?njL;i)(hT@uLpb_zJz+6kMi5ywKc1Q&6L(~?jGhK;H5P6)OehlmV85R%VL+>i#{bZ2nV!#P{lr=S%3ZIic6e>?!CYlLu(zOu3wWPNiv*;fXnmoc9HUHN^;(NWNNDK>=F#-(^zG&J+zfy5?STmmEtJ1s++MuBoHkGld9nWIOM!m<_3s{b-FR=XB{zlJF1Vu7VE=iLJ7_wYDyT!Kxvy-O#~oODcn~Aa;CSI4XV^WQC1fI6t7FZ2$7ruv$>he?1C8m%NZMA$C$Ak-=M*5Gy=t`gQb%v1Aib(F3)1ak7BFOVW@qv>fud$7{mK>|w%6gCYUch2TQoj@2XqXIW(fkpbP^Hk8&rcW^rqUokLGUEso@MnUXYQa6?5C&Tfh-4gE<Wc+FtBj*Au(j;Wn7&AM<dT?Xzj7VxA0NOsTO~c<QD}x{tV-e1vFT{(}mR>pL+()0t*%-Phoy(%9Q?6C8v$3b4)1T)`aH)Q`mo2hz5fEEk^XnS<~O&v3`mHZ=vOodN~ks#c1ZUe{IWhl9S#;yB=T%qr{(Zfuc$h)xGr>fg^eolab)XPevJW*RLV0(7yvM?f1g+siTxnNPm!gv^ju46N(lvrYQ<Ej`<Cc&PwE;!xX#w*BT_sTYL1a_l`*my9Z2b-Do@8Dq~hK6ScB1}>y<`tx))H&7?eVd(do4hwa9C%n?pdoCt#mOXCcK(sDux#`6*B87|-tLJ7G7<}l+O7mp(q-ehrx~V*fbRTpZ`3nZl7y8Dq(nudOO7nv(%e<duYs2Y2$|>3(uU6}q-@lX$nv|du?64~k&-<VPb69dQ*g(|Oxnn%MRoB?`-O<sW#)xh!^#oTv{xQ^C8N$THw#)S8v45)p@7{s&yr;_dT>I$hD~x8WF{>U%(QOU7TX@k<vUk;|ZK`?C&Z<Je)--#{3aAd-R}VkensT(?9N!Ohc*oWRA0Z9+4R4GkW_X}k1D2t=O@Jg1UYIu>lxScFicBV|)h$feVs@y`_NBeSy3?Q`ftM>xbZ}_;u~w$}KU~X!kcX8{@^rKe*yXc+sjB06{s4bE1!}=<kays<zzTWGKiKy&@HzD3hiHQ#s1%vvKMXvVBnDyqHu0PPca(lXTkw~BkopAv^M)Ay_#LhUQG(HTk~loo|KUNW1w=ox-lJo%yDT&lO{cG`QhMabvThTzGaoNhjx6fGduTg|b(H&={^JJbp9s9ZueW3BiEPs+Q$od8nXAo{WLa7er(@k|Unrjb2JbyH>A*`%Q|iKZ!$Va3l&s-6i4iff-%yCIxY|$w+W`nea&(+W27#8=#Mabw3wNiFzE5_${#Xx0V`hzkJ%Wf1;*-vc9NKE4o;<KJj~|>4xLweF&$*GR%!T0ORh`}J`I=o#bA~23EuZ`cj2vw*s_xnRlKq^^9c`Pn2jQaQKn|Tp<45%_$!B(HvWgDZn!@6L15ir?1QY-O00;mTrHox{G{Gxk4gdh1DF6Tx0001Ub#QQRa&#|qVQyq%Z+I?nd7V0KbK5r3-!qf{fQS7;ri@O>rJY`SdghU3CQ)Kbt|ZrYlXf@|xv~&b01p8D(p>)gGYfzuNYP2}l$n?Wu&>x%>@FAt!LPt`At5KFWVckq^BmNT79~+tSqiBM+-pfQ4LR9KaUd)c{I4&`FVmli0wARnx4<dSVDw1|J_>^1=@YXsO?Q>9B%~=}2ZM=nE;Q9laP{<w8_V=V35rlfvSw^g)xKcc=KY{<GpU<bp&W&hYFt;Nzo2^GEK=3Blp+JwlG5w|%}Z6W+@WzSxQRQ)8<y^BLNC%g#&dC(s)M+JdTBU2i9f^_Qe^R3Q>m*mzKpkw=W$jD1#u>UYKVbXhZyde&O{FJHR!CMO5sDv^0=TC&-Sr|0;qym0ncL%^1wL4-chEbr%yJ?dXt_e>kpgdMVc&rB@+_7o32ilt8_NK*j%oX)L#-jeeyQhq_cPPvr{r5$WnM2li)4r)8cxr;Sj{+ZuIVIaoYaPMp?=@QcD)ole44)IagOk0STwu0&)X>vRt0k;L+13zs}e5le1(9>Q|=Nwtyk1`8vItFHV<NLvW7(9LY6Tvpp-0x$?kJAFE`x>8ZogSwW@;fV0uXa=zFktMG1wu#v+vJDVqqKBig0fb0JN)A{rwHKS`E(>X0IPZxr5t%7D>hBmB4YMvsTyTk{}=X_xEXId8X(_^#_WRd)1lWwLbJ-`LrBk+c9A2FWxFADCEohOUS9-?#Ll?BJi9`W_%$pFZ@+73Y3ht_8CJ)JEtkM;#&k?EPJxbDe~KsD@<vT8u1EvwhZDQ}X03=v*y$@ulv09ha9*~Qg*v+AsIyJ&E)H`7frh@5H|;;kKUXfBrP4tEzq>2pwuUc=R()70=+7t_`B-13M|(bFgEqzN-V$~EZCUINWe?eWn?J6)WfCCEsUeCRL&a5KP&Z`tSTx6u%5JrSpy&2;uIoi8pfJEBgtrrF-IHs@v4_0H3)<?6Ka;F<4-<e!7O{{RnLL1o_RzveniZw1TK(y3_>!TL`kc(Yt3Z&%C9Mc*#p2np9xR6O^Br1PTL<!Y5IHtFWwDw#HbA6$g0qy+A^X>OyXkvn?&WO<P+(u>t{maNx4*s=tU2OKC2MfFY|Y0O9Eu%z?z>D$D|^-Bfv;Z0Q(4&nSjuVFzCeH-kNc>074{d~7+t;I5dnph>%O_IJ}p7<=x%!&M7Y?s?lkZDV}CfKUq8vG2=yRGcuS%aSQosb8U%{2H1<!HRRi@#RaFPF*cpMCsBRsS)C0Zk3i?Ah6Ly`H~a^ck2c#jfj}--xf%_Z)nctS`?yyS@Td9l#o0YjPbR{AY3^@?LDu*nw#kW}~&1RfY*<^x6uR?idugO38$LY()(Nm*=IJ-?fqU$5&BI!r+tG4o~a~dTnjm?u4hkFgP%t-U)fb__YI6><>t_fjrRr$0uo~*)606O7R$Wy4x|%^usZ9DVdOVrhz13pt3#WRbdJCQ2y@gFS*yibIAX+9>ZWu70ZISRlT9egk!EU8Y9ohkG>4Y%0IwC$N`B^|ATXb$bjCY-@<4XJ%+ZUjrU?Z%`!aq8NdFvCeTd0gv&^6ZKb5wknU(zn1pO#Pg@bR(6s1npS6kJV3Xtffw;r|8_J4GLO4|lBu0TmN+E0BgCJOIOvX(a^n51)hy+uYNT5pam}G)0BQoSf@Zy1NABf&FMfOy3P|6l-7F`ZIlBQ^uX&Ndhc5#E|Sxj=!loe{S5WG<y{!~?h45Lv4X<;I71r)oH11FOjkrfkZO88gBB!suLsGz1<lVCf-g(hasqbey=(5R;&S);_7DcuPfmJ)K7VHwrPf_p3~J^5)gu8HJ8^MY|86EizH2rjhXEDIy@eGOoj-tAcdWFx!WfT{{jCZr)3dh)ZKTi`)hC|ybJ=6qxa$~fcKMpurp=SPhB09Jo3;Qx|wqsMlg!JrC&GCVLIjz{B{Kj1P46?ytod;0Q+A44>&Mn~)#6w2sI^O0NQ2;4EfH|4hl8i^8k7|3l9VHK^k1bXn~-w8>!g~)CQ<AiCDVL=buoW6ETM|f6*FUBv?1MyE3lWh?AhSxGRs>&R7ZV)<toO0cQJ>1);&=c}tv(9jT$McvR)OAem%E>q;MLB6qquJUv!qg(yddGUbiv&@`<Yi1=j>lt+Cff%IyU^l_qL>8YjzeB|6dWVwkP?*+x*{0Dj<UrtGTso`Kdn3(?zQ2g=Dh%Zt@mWoll1C5eVc5sTscb?Z#VCH;*81PCpGBbC*;-mZ$HK)$OP9?6e$u(?QF{UEiG7H^SiBfJCIgYCdo=G&amN;+L_QH{hqvV5RdT{BmK}qMW{cT=Mt0>yLzyzB0JdEhY6u6rw8b0<(q82_-WizN!_q<jM{Y_CUH;QZd$Sxr?-?97@dPZ!)(d&4wq({OzLByZ*#VD<oK!W%bG<*D9<gtCDO81vivKIc_1ENQtVg(Dezk+1wR1SVIeYFG)9ImWMX~a&Wt1|QQS5`FlQ1nEhGbs|DS`i<!pL3y|_4?Zl=L&ivbhP?g;q{38bJ0lkyB!0Kvs-`F1ru??Ywca1cC*Nw7)IFZ>w|2P{j2&A{*%O9LZQ&F}+8Cy#rp92NRus98HY+~iD#CB+I$P4I|_3EVTKQ*mQnyXyXomTBT$*x-l^d7OwJXM$-ss4)7{Zj!e-sR@FixCJR$4ytDLJ7P;k<u4{T@Sq5lKr*V}IpYerVwkD?OgP+vBn8l0Ae1P`1kY<!IYSc$u8W7~2$>UqOYw}%_9PQkkz-N;RM%!im=c94XGRv6&&-5;zJZ5PRhoq2wQ~Vf$PGNi?v-&O)X0H(s;IZFx3pG6y|Qy?TUTO=aiy_+9U5SzrF9{1!ub(S9a|!<-3n14xP=TRfyr7JM}F+kZ{yC`_m;^4!wy_n^<6Hl1*u)Or@N1y;(jL+i`zLL)f9Whzm0>@C&75Q3sB8pCZElsFTsG?l#m+o&?8XmFT#W<_-*{#IOrczgRvB;cgnj9d&S^dL~SCwyyFBd?t!@EpKM_#BoL;FthkB^<5^MVnBHXA=_MuQP$-jlh)NS|e+;Cvz%@vh&vw#QOiIzwOdp-ft&lTXVrB5l^m#zOH@5>L{O?s5Vg7KG&)O@J39*8Q4Z@gUid_Fcj>-7`#n}Gr;6Uo;ql^jGfT*O@jigSuJIb)}-cPNa!c1`e_<L{ilh~38X<H#-%bcGY%7>%m)Z^@v*m_)H;q@p-=14F_B$*7<qJt|(rT`t8a-2-a_#V?Hj5F_-C+YI!eKOmmXY=#<CjBr!J4=_QRguolmg{7gY1gjtnEzXQN?MvGt-!2GG$T<@Ml<|~h|cVhfaj3+8I+owPz8y3WP<n9YB)+$yb4NFZ!eB^q$zTG=6vr}XU|gKqS>z5@uR&o7fX#gBGj$QL<u>`3ZT3y3EgRs1hBkRb?`TJGvt`SQ^K(kRS<Kn)y?D4{!G;97-NqIW>Sf4w08}q-ZcKOXbU@wV)DayTqk2g5_MKbk5IIYr`O-YVwZVHjHn&gjQq`TZJtKpqY%URPLN5j1u@|KP5aNY*B7n5A{yUX-Mg`un3(R$zpz(0V5!bZ5n^Q7^#!m=q2)U!nXB#NIsm6EcLUF2a%->eQtTm2-q1pIdH_w4gyE+h{=eCYmnXr_V6i1iOggrUKN~x-F#1+<-ZV@4;e_o-7-oecOd0(UAxS@Zw`4GN$0wI9<D*UP$Yg@5s0)n#4;P26g8GDxb8;h(qhg+0GA){~QZwxjPyI;CU9{SYA?j<g-I5V4%ep!pj$oLV`g@j*6zH^|N~b0mgueUXH8x0WSdoc&=^b2Ve`Df<d`G5)!(H*<&PmJ&?a66627iDQ_ULvDDe`7|wob@jNU~ZjSLyn4hF1xrW4G~`5t3x1>n`6Bs(9>$bXNn_U`+7GJ*Mu-w9cYRddHosz&*r-%4-$-IhgSi+r2pMlHp$CtocL$t0gJ2Fp7!$XuvmQw`i1Y8-P(!x`fGih6@C4GK$+|rp2<SJTJhcO?!~cZrR7*<4%TvM}}n>4H*p$`R-Yh!-U}WD-5G)p>}p6bPXF!@3{ygTf*2ub1GN@9#uox=SnDp(&9_q6c(tV9kM9xGoo}H^-$Kj%J1GZiNp(=M_jIx_2$%GHmrXpxiGRGsJbDv_AR5t=h+^z8?vpghjH)M+Fl{XouOr=kH$==*0jqEvz~{E!vP)p@fg>BxH2l3(l4`vX#$2Hu~vk84ExUxv_#EYJB)t!BZ%#*O$MsMoMqb2>SOZk+2{U;C9hj^`VxILM;zRhfmkGz2`Z27Z)~E_QGBv)Za<C*ThX2Vx@oqlzZ?fcU3u>}z90WI9*<v*U&U5c#%n{<zd#BjTfs+d3~wE+9>ML29;4GloI1ewl4Z2W#j^h9<=^CTF`q3@6V&~DwOpLzhb8|e>&x{;vN%mn2NK98=cwbm;pgZqL?dtS_Pp$(n>G#X*mq=umjp_)qIj+<g+$EvVYW2eQyVR?p2YB5NrH98186T!H+ECsa`bb%x(oQ<=760mfFq@2UPR3mrg4DB(s*lR_Rg}K2$KK72=d1Lyo02sfQQ6ks0P|GPK)AkZ!v*F8>jh$mEm!yj{YkrGDwflGGy03$?)P)?ICxEnLU}layjDbX=r=QcL<>aG~N2~II2%yix+za{qFWxnw&mGa39U}srGuF9ZIH18t8NSc)e!lF{@l~OiT<S1a6fFhf+VFZ5?I%&6QJgk%8`ZR3sdwC1|G-uf*^|pjj8h<cH|#lm7=$O9KQH0000802QT-UDp#<l|2Ul0HPEC02%-Q0CRP4aBp&SFK{tmcWG{9Z+BmFZEtI3E^v93SX*z~xDtNXub88kO08CK(k)Odj)9Xp$u?-}WaH$xiy#naX&iGaQz}Wt&Mx-9FNUOUww!kTU`XW5a4z3mDBt(5N)(`1T*0E^c?P18YnJEFPzYcka1(*RCzL<2RP!gMF@rf5Z;v5E^;H)oFp)u;7Yc!E1;s|dhKsD&#J=x)9$%M*)WGCp$)v*iJ=M=8DqsrIdP!A_QWhyHRj+8iZWyYHXWmj4>zdWAZ@6egZ7e~_^eX3zn&O)2mFIneF{JUFi_^=?!2gO;VE*>lkDyYR<V@)Vr7Yz5R#q5#cRlJ#p*&3Md1=m+f|+JgS7ngKGcBuBR}#ZtJOF@X$uZAV0%Hiw0{!lrC;A0`y6_{|#HaJCo6|7b+04ruR4AV?Genoy^V#jq0M)6D$;(8yT<17U^3XiJ*;P=q+VwV;g#-aybWE#%ezy7IM?=fM4=;b2@jvkZ$KkCnlcExOvSLyl;Qb!KInVPGttDSn`oJOQIeXmY4u8aN{${o+Hgl5_#_59rP8W56j}H^IC?KLVPLrpCXGyt7xSHwgLX?#@vOb<nPcP2~iLNUB15{^(_F*Dxc$);*vPfUffYv>Mzanx}YFKvQuWnZoS$1f<<k?`(1il{FdGI_h!zC=Z$by_NA`oni5lGY#yk_!IIc1ju#_))mX)Rkq8|<ZsB`T^oFec7=k;z9}hQ^R{r2`|*Y)aIX6tEPY=S@D?x^gi+zne~Of4@EpHt~n6t4m|xe0pk=^5o{^bLgcKnWkfm!baAewZxy8Etl+bhsxST_1oq3gtB|^wZ%@oZ9Fyb(xnVNTj!lhcM<p#TIg1t#u^(g4@I@^GMtHOT`O*KLJhD*F!|7R#UtvHXI(MBqPFZ7Ar40uov61iP2=mUi|OszO;7{ENVI_M%bd{Kl&x{@5{wJokB#wRy%l;-T=7NTbIFCWn*HBy_05}4PeV_k$Ohv&Ly>((rPw3h@--Hfu7gVlD#icAL^shUo!s-?#q_p*o*SpNVeh_m>DuSkLFO29N=V_(StZg{Pt{L72s*#F5HyA!0^ni%?c=d4=l~oCaa~*Dx^cL>P8u8AHjL}qvQH8CbH?>~A!l4X=6JRE15>>NCI`)?3*wgRw8*e4<yX{aTdpTXR{LfU-b0X-m?Kj?X(qcqGLh}V$R(FXx#pr%C5Y*^UVKRb8~)Ih#3z(|`5fRDBfu@nlq(!h3xScF<r0%DWB((Qi$YTV#up;P5=DkWpBCxY`1;6?;B`cko*D<CtEIRl-EfOkHjDfT1EnQTwVR!Ygo-PSp(FdZlb?KeV@AH1{(cU^c!gU-O;aZoQ3JogR&cAS{U1dz+8&MU&o0_y_!2~+4Zl^*6lca2+DXqexgd=nQFms%Ahg^xnZnq%H`fV@%4G4qZGl=ow_+6`tDXnjDM9HtU6>9)IaVwKrF)yr{03v=m1Zwp(@AM;txhVz33th&S}sur?cf|!?>SD_S<VFp_ex8OY3SP9gR`aM4V&Qo$*tk)t)}a&zhK<`ot1NztDU9M_jug#amgeKy{kpMc$R1!H@rcP=xjL@{;O~|9RHhqXr4`$aK&}7+K4QIWJj`XPcE4|A*Y}1UXHO*lxLlA7!z{!LXeM+-}lM+a$w>vc@{shyh0d{4QAt#XM0q1W2+lrtyZog$Wa7ou6FdQInrFUvb$wrklHmyBfc+h$8$|C#jK=yGQi<RC@L9kbZif$D`LDZM4=18(;$R5@b+Cpvsv*R4bW}2l45%t|23j$i&}y~P+SkD5sX4I_xRoWzScC>1XN2R3kxFb5tw6Cj#vhxc=UcR^Nd16=)9=}@mhTD-$d;79F#3Cka4=PYf!6V1A2vk+Y(c{q}vG5EuOCBTot*wySrPvf8Zh`QB^rruXYmXpqVe5_5fU&gDHV`T;nJLW8(ejA)+%og$}<_*$hV8qobn;jz-5}1nt{f`!*Vl&dI3{yNA+&fVslD@>&2%SlhwLbRfEq-oIA(&B;2Vwh%t_6?KuIX{^<?C&sjs;|Px4nPyVwu60t~;`T%M1O3FEKZH1QSP1_a!|1#CsNvv(ZO8K(6EvUr?Qw2Y*{@Oc9J8xPZ7%I~)MiQ{eZeU*Z0iAer&(x7OUZ@qgLvs*pUh^zz}c5G2>yBnui`%nF6@1YJVFmPystz-Z`B%wR<HgJU9-Zvw%9LJ0xHpdnbN3ii`PXNnF5GP)$1;@%H%p3jTwwc$oz9MxxAX4#cfu&9?u1R3Twl_m(X+49-#h3387yz!0mxxzXopxL>s8=)Jii&IzoFpdWph`>cE6BWJ()NhkOZ1LbFJckP&{8tQi+c;#*s2QmH@f#V0OU*YqYGz{;3qSyIO_@Nr9{EZvpI^kL2tx%soCrmv8wRS?EBgn0h|P)h*<6aW+e000O86{U<_uu|4$n+5;?*9`yw2><{90000000000fB^si003ieZf0p`E^v8JO928D02BZK00;mTrHozFWb<fE4*&p+C;$Kv00000000000001h0m23V0B?70Wn^DtZ*FvQZ)|feaCuNm0Rj{N6aWAK2mlqOj9q9SAPOWF000F>000pH0000000000004jiJ{AA~b9HcVZ*p`mZeet3c4aPbc~DCM0u%rg0000802QT-U2HVLD`E}+0G%lS01^NI00000000000Du9JEC2v=b#QQRa&#|qVQyq%Z+I?nc~DCM0u%rg0000802QT-UDp#<l|2Ul0HPEC02%-Q00000000000Du7_I{*N4b#QQRa&#|nF<*CSZe(wFUvq75Yh^BQc~DCQ1^@s600jUA06hT!0GL7m0000'
PROXY = '//! Keep direct QA fixture compilations on the same installed Rust Windows LLD linker.\n//! Cargo and test fixtures receive the real compiler\'s stdout, stderr and exit code.\nuse std::{ffi::OsString, process::Command};\n\nfn has_codegen(args: &[OsString], key: &str) -> bool {\n    args.iter().enumerate().any(|(index, arg)| {\n        let Some(value) = arg.to_str() else { return false };\n        (value == "-C"\n            && args.get(index + 1).and_then(|a| a.to_str()).is_some_and(|a| a.starts_with(key)))\n            || value.strip_prefix("-C").is_some_and(|a| a.starts_with(key))\n    })\n}\n\nfn with_linker(mut args: Vec<OsString>, linker: OsString) -> Vec<OsString> {\n    if !has_codegen(&args, "linker=") {\n        args.push("-C".into());\n        let mut flag = OsString::from("linker=");\n        flag.push(linker);\n        args.push(flag);\n    }\n    if !has_codegen(&args, "linker-flavor=") {\n        args.extend([OsString::from("-C"), OsString::from("linker-flavor=lld-link")]);\n    }\n    args\n}\n\nfn main() {\n    let args = with_linker(std::env::args_os().skip(1).collect(), env!("HARBOR_QA_LLD").into());\n    let mut command = Command::new(env!("HARBOR_QA_REAL_RUSTC"));\n    command.args(args);\n    #[cfg(windows)]\n    {\n        use std::os::windows::process::CommandExt;\n        command.creation_flags(0x0800_0000);\n    }\n    match command.status() {\n        Ok(status) => std::process::exit(status.code().unwrap_or(1)),\n        Err(error) => {\n            eprintln!("starting the installed Rust compiler failed: {error}");\n            std::process::exit(1);\n        }\n    }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n    fn values(args: &[&str]) -> Vec<OsString> { args.iter().map(OsString::from).collect() }\n\n    #[test]\n    fn direct_fixture_receives_both_linker_options() {\n        assert_eq!(with_linker(values(&["fixture.rs", "-o", "fixture.exe"]), "owned lld.exe".into()),\n            values(&["fixture.rs", "-o", "fixture.exe", "-C", "linker=owned lld.exe", "-C", "linker-flavor=lld-link"]));\n    }\n\n    #[test]\n    fn cargo_supplied_linker_and_flavor_are_preserved_exactly() {\n        let args = values(&["--crate-name", "owned", "-C", "linker=selected.exe", "-C", "linker-flavor=lld-link"]);\n        assert_eq!(with_linker(args.clone(), "fallback.exe".into()), args);\n    }\n\n    #[test]\n    fn compact_codegen_options_are_not_duplicated() {\n        let args = values(&["-Clinker=selected.exe", "-Clinker-flavor=lld-link", "--version"]);\n        assert_eq!(with_linker(args.clone(), "fallback.exe".into()), args);\n    }\n\n    #[test]\n    fn version_queries_keep_the_real_compiler_query() {\n        let args = with_linker(values(&["-vV"]), "owned.exe".into());\n        assert_eq!(args[0], OsString::from("-vV"));\n    }\n}\n'


def need(ok, reason):
    if not ok:
        raise ValueError(reason)


def sha(data):
    return hashlib.sha256(data).hexdigest()


def save(path, value):
    with path.open("x", encoding="utf8", newline="\n") as stream:
        json.dump(value, stream, ensure_ascii=False, indent=2)
        stream.write("\n")


def inventory(root):
    rows = []
    for p in root.rglob("*"):
        meta = p.lstat()
        need(not p.is_symlink() and not getattr(meta, "st_file_attributes", 0) & 0x400, "源码含链接")
        if p.is_file():
            rows.append((p.relative_to(root).as_posix(), sha(p.read_bytes())))
    return len(rows), sha(json.dumps(sorted(rows), ensure_ascii=False, separators=(",", ":")).encode("utf8"))


def unpack(archive, out):
    need(not out.exists() and out.parent.is_dir(), "要求已存在父目录下的新输出目录")
    need(archive.stat().st_size == ZIP_BYTES, "源码ZIP长度不符")
    raw = archive.read_bytes()
    need(sha(raw) == ZIP_SHA, "源码ZIP SHA256不符")
    with zipfile.ZipFile(io.BytesIO(raw)) as z:
        entries = z.infolist()
        need(len(entries) == len({i.filename.casefold() for i in entries}) == FILES, "源码ZIP成员数不符")
        for item in entries:
            name = PurePosixPath(item.filename)
            need(len(name.parts) > 1 and name.parts[0] == "HarborDesk" and ".." not in name.parts
                 and name.as_posix() == item.filename and not any(c in item.filename for c in ("\\", ":"))
                 and stat.S_ISREG(item.external_attr >> 16), "源码ZIP路径不符")
        out.mkdir()
        for item in entries:
            target = out / item.filename
            target.parent.mkdir(parents=True, exist_ok=True)
            with target.open("xb") as stream:
                stream.write(z.read(item))
    source = out / "HarborDesk"
    need(inventory(source) == (FILES, TREE_SHA), "解压源码树不符")
    save(out / "source.json", dict(passed=True, files=FILES, tree_sha256=TREE_SHA,
         zip_sha256=ZIP_SHA, zip_bytes=ZIP_BYTES, source_only=True))
    print(f"源码验证通过：{FILES} 文件；{TREE_SHA}", flush=True)
    return source


def build(source, out, cargo_home=None):
    need(os.name == "nt", "实际构建要求Windows x64 Rust MSVC环境")
    helpers = out / "runner"
    with zipfile.ZipFile(io.BytesIO(base64.b85decode(HELPERS))) as z:
        z.extractall(helpers)
    sys.path.insert(0, str(helpers))
    from owned_controls import Run
    from config import CHECKS, VERSION_TEXT
    real = Path(subprocess.check_output(["rustup", "which", "rustc"], text=True, timeout=30).strip())
    linker = real.parent.parent / ("lib/rustlib/" + TARGET + "/bin/rust-lld.exe")
    need(linker.is_file(), "缺少Rust自带Windows LLD")
    proxy_src = out / "rustc_proxy.rs"
    proxy_src.write_text(PROXY, encoding="utf8")
    proxy = out / "rustc-proxy.exe"
    env = {k:v for k,v in os.environ.items() if not k.upper().startswith(
        ("HARBOR", "RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS", "RUSTC"))}
    env.update(CARGO_ENCODED_RUSTFLAGS="\x1f".join(["-C", "linker="+str(linker), "-C", "linker-flavor=lld-link"]),
               CARGO_TARGET_DIR=str(out / "target"), CARGO_NET_OFFLINE="true", CARGO_BUILD_JOBS="2",
               RUST_TEST_THREADS="2", CARGO_TERM_COLOR="never", PYTHONDONTWRITEBYTECODE="1")
    if cargo_home:
        env["CARGO_HOME"] = str(cargo_home.resolve(strict=True))
    receipts = {}

    def run(name, program, args, seconds=900, additions=None):
        receipt = {}
        try:
            with Run(out / name, out / "profile", receipt, hard_seconds=seconds+10) as session:
                # 保留Run生成的私有profile和精确环境。
                for key in list(session.env):
                    if key.startswith(("RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS", "RUSTC")):
                        session.env.pop(key)
                for key, value in env.items():
                    if key.upper() not in ("APPDATA", "LOCALAPPDATA", "PROGRAMDATA", "TEMP", "TMP", "USERPROFILE", "HOME", "HOMEDRIVE", "HOMEPATH"):
                        session.env[key.upper()] = value
                session.env.update(additions or {})
                text = session.capture(program, args, timeout=seconds)
                session.finish()
            receipts[name] = receipt
            print("完成重建阶段："+name, flush=True)
            return text[0]
        finally:
            save(out / (name+".json"), receipt)

    run("compiler-proxy", real, [str(proxy_src), "--edition=2021", "-o", str(proxy),
        "-C", "linker="+str(linker), "-C", "linker-flavor=lld-link"], 180,
        {"HARBOR_QA_REAL_RUSTC":str(real), "HARBOR_QA_LLD":str(linker)})
    env["RUSTC"] = str(proxy)
    cargo = shutil.which("cargo")
    need(cargo, "找不到Cargo")
    common = ["--manifest-path", str(source / "Cargo.toml"), "--locked", "--offline", "--target", TARGET, "-j2"]
    run("build", cargo, ["build", *common, "-p", "harbor-dock-preview", "--bin", "HarborDock"], 1500)
    binary = out / "target" / TARGET / "debug/HarborDock.exe"
    need(run("version", binary, ["--version"], 45) == VERSION_TEXT, "重建产品版本不符")
    flags = {"ClockCheck":"--clock-check", "CalendarCheck":"--calendar-check", "CaptureCheck":"--capture-check",
             "CountdownCheck":"--countdown-days-check", "TaskbarCheck":"--taskbar-check"}
    for key, flag in flags.items():
        need(run(key, binary, [flag], 180) == CHECKS[key], "重建产品检查不符："+key)
    need(run("OrganizerCheck", binary, ["--icon-collections-check", str(out / "owned-organizer-qa")], 180)
         == CHECKS["OrganizerCheck"], "重建收纳检查不符")
    components = {}
    for name, count in [("harbor-clock-widget",47), ("harbor-calendar-widget",92),
                        ("harbor-icon-collections",21), ("harbor-capture-editor",46),
                        ("harbor-capture-panel",23), ("harbor-countdown-days",22)]:
        text = run(name, cargo, ["test", *common, "-p", name, "--all-targets"], 900)
        rows = re.findall(r"^test result: ok\. (\d+) passed; (\d+) failed; (\d+) ignored;", text, re.M)
        need(rows and sum(int(n) for n,_,_ in rows) == count and all(f == i == "0" for _,f,i in rows),
             "重建组件测试数不符："+name)
        components[name] = count
    need(inventory(source) == (FILES, TREE_SHA), "重建期间源码变化")
    result = out / "HarborDock.exe"
    with result.open("xb") as stream:
        stream.write(binary.read_bytes())
    save(out / "verified.json", dict(passed=True, version=VERSION, files=FILES, tree_sha256=TREE_SHA,
        zip_sha256=ZIP_SHA, exe_sha256=sha(result.read_bytes()), real_rustc_sha256=sha(real.read_bytes()),
        linker_sha256=sha(linker.read_bytes()), proxy_sha256=sha(proxy.read_bytes()),
        cargo_build_jobs=2, rust_test_threads=2, components=components,
        natural_exit=all(r["job_empty"] and not r["forced_cleanup"] for r in receipts.values()),
        source_preserved=True, release_qualification=False))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("zip", type=Path)
    parser.add_argument("new_output", type=Path)
    parser.add_argument("--source-only", action="store_true", help="验证并解压936成员，不启动编译或GUI")
    parser.add_argument("--cargo-home", type=Path)
    options = parser.parse_args()
    output = options.new_output.resolve()
    source = unpack(options.zip.resolve(strict=True), output)
    if not options.source_only:
        build(source, output, options.cargo_home)
